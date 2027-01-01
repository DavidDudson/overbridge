//! Approving a waiting plan where it is read: which document asks, and the reply that answers it once.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::gui::Requests;
use serde_json::json;

use crate::requests::PromptReply;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanAnswer {
    /// Approved; every edit is asked about.
    AskFirst,
    /// Approved; edits are accepted as they come.
    EditFreely,
    /// Sent back without approving, so the agent stays in plan mode.
    Comments(String),
}

impl PlanAnswer {
    const fn approves(&self) -> bool {
        matches!(self, Self::AskFirst | Self::EditFreely)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    ws: String,
    request: String,
    plan: String,
}

#[derive(Debug, Default)]
pub struct PlanApprovals {
    waiting: Vec<Waiting>,
    /// Answers by request: one sent is never offered again. It holds the plan an approval approves.
    answered: BTreeMap<String, Option<(String, String)>>,
    approved: BTreeSet<(String, String)>,
}

impl PlanApprovals {
    /// Takes in a read of the requests view. When the waiting plans changed, returns the workspaces
    /// whose plan newly waits. A body that does not parse keeps what was read before.
    pub fn read(&mut self, body: &str) -> Option<Vec<String>> {
        let requests = serde_json::from_str::<Requests>(body).ok()?;
        let waiting: Vec<Waiting> = requests
            .rows
            .into_iter()
            .filter_map(|row| {
                let prompt = row.prompt?;
                Some(Waiting {
                    ws: row.ws,
                    plan: prompt.plan?,
                    request: prompt.request,
                })
            })
            .collect();
        if waiting == self.waiting {
            return None;
        }
        let new = waiting
            .iter()
            .filter(|asked| !self.waiting.contains(asked))
            .map(|asked| asked.ws.clone())
            .collect();
        self.waiting = waiting;

        Some(new)
    }

    /// The workspaces with a plan waiting.
    #[must_use]
    pub fn waiting_in(&self) -> BTreeSet<String> {
        self.waiting.iter().map(|asked| asked.ws.clone()).collect()
    }

    /// The request the document `text` of `ws` can answer now.
    fn asking(&self, ws: &str, text: &str) -> Option<&Waiting> {
        self.waiting.iter().find(|asked| {
            asked.ws == ws
                && asked.plan.trim() == text.trim()
                && !self.answered.contains_key(&asked.request)
        })
    }

    #[must_use]
    pub fn waits(&self, ws: &str, text: &str) -> bool {
        self.asking(ws, text).is_some()
    }

    #[must_use]
    pub fn approved(&self, ws: &str, text: &str) -> bool {
        self.approved
            .contains(&(ws.to_owned(), text.trim().to_owned()))
    }

    /// The request and the reply to post, or `None` when this document asks for nothing.
    pub fn answer(
        &mut self,
        ws: &str,
        text: &str,
        answer: PlanAnswer,
    ) -> Option<(String, PromptReply)> {
        let request = self.asking(ws, text)?.request.clone();
        let approves = answer
            .approves()
            .then(|| (ws.to_owned(), text.trim().to_owned()));
        self.answered.insert(request.clone(), approves);
        let (verdict, field, value) = match answer {
            PlanAnswer::AskFirst => ("allow", "mode", "default".to_owned()),
            PlanAnswer::EditFreely => ("allow", "mode", "acceptEdits".to_owned()),
            PlanAnswer::Comments(comments) => ("deny", "message", comments),
        };
        let reply = PromptReply {
            ws: ws.to_owned(),
            body: json!({"type": "permission-reply", "request": request, "verdict": verdict}),
        }
        .with(field, value);

        Some((request, reply))
    }

    /// A reply that failed is offered again.
    pub fn settle(&mut self, request: &str, sent: bool) {
        if !sent {
            self.answered.remove(request);
        } else if let Some(Some(plan)) = self.answered.get(request) {
            self.approved.insert(plan.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::Value;

    use super::*;

    fn waiting() -> PlanApprovals {
        let row = json!({
            "id": "chat:w1:r1", "ws": "w1", "argv": [], "cwd": "/", "why": "", "tainted": false,
            "taint": [], "createdAt": 0, "expiresAt": 1, "status": "pending", "digest": "r1",
            "kind": "prompt", "prompt": {"request": "r1", "plan": "# Plan\n1. do it"}
        });
        let mut plans = PlanApprovals::default();
        let new = plans.read(&json!({"rows": [row]}).to_string());
        assert_eq!(new, Some(vec!["w1".to_owned()]));

        plans
    }

    #[rstest]
    #[case::the_document("w1", "# Plan\n1. do it\n", true)]
    #[case::another_document("w1", "# Plan\n1. do less", false)]
    #[case::another_workspace("w2", "# Plan\n1. do it", false)]
    fn only_the_waiting_plan_can_be_answered(
        #[case] ws: &str,
        #[case] text: &str,
        #[case] waits: bool,
    ) {
        assert_eq!(waiting().waits(ws, text), waits);
    }

    #[rstest]
    #[case::ask_first(PlanAnswer::AskFirst, json!({"type":"permission-reply","request":"r1","verdict":"allow","mode":"default"}), true)]
    #[case::edit_freely(PlanAnswer::EditFreely, json!({"type":"permission-reply","request":"r1","verdict":"allow","mode":"acceptEdits"}), true)]
    #[case::comments(PlanAnswer::Comments("why?".to_owned()), json!({"type":"permission-reply","request":"r1","verdict":"deny","message":"why?"}), false)]
    fn an_answer_goes_once(
        #[case] answer: PlanAnswer,
        #[case] body: Value,
        #[case] approved: bool,
    ) {
        let mut plans = waiting();
        let text = "# Plan\n1. do it";

        let (request, reply) = plans.answer("w1", text, answer.clone()).expect("waits");
        let again = plans.answer("w1", text, answer);
        plans.settle(&request, true);

        assert_eq!(
            (reply.body, again, plans.approved("w1", text)),
            (body, None, approved)
        );
    }

    #[test]
    fn a_failed_reply_is_offered_again() {
        let mut plans = waiting();
        let text = "# Plan\n1. do it";
        let (request, _) = plans
            .answer("w1", text, PlanAnswer::AskFirst)
            .expect("waits");

        plans.settle(&request, false);

        assert_eq!(
            (plans.waits("w1", text), plans.approved("w1", text)),
            (true, false)
        );
    }
}
