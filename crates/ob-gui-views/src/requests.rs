//! What waits on the user, and the two-step approval that is the only way to decide a request.
//!
//! Requests are user-only. [`Inbox::confirm`] refuses under an agent, and a decision needs two separate acts: pick approve or
//! deny, confirm. A request that changed since it was shown (another digest, no longer waiting, expired) is refused, so the
//! user never approves what they did not read. Nothing here runs: the decision is an [`ActionCall`] (`request-approve` or
//! `request-deny`).

use ob_proto::gui::{PromptRef, RequestHanded, RequestRow, RequestStatus, Requests};
use serde_json::{Value, json};

use crate::call::{ActionCall, request_approve_call, request_deny_call};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// `workspace` also lets the workspace run what it asks later without asking.
    Approve {
        workspace: bool,
    },
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Requests are for the user.
    UnderAgent,
    /// Confirmed before picking or choosing.
    NotAsked,
    /// Gone, decided, or changed since shown.
    Stale,
    Expired,
    Sudo,
    NoText,
    NotWhole,
    PermissionOnce,
    HandedOnce,
    TaintedOnce,
}

/// `overbridge` arguments the PRs pane asks the shell to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command(pub Vec<String>);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Step {
    #[default]
    Idle,
    Confirming {
        id: String,
        digest: String,
        choice: Choice,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seen {
    pub under_agent: bool,
    pub whole: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inbox {
    step: Step,
}

pub(crate) const fn waits(row: &RequestRow) -> bool {
    matches!(row.status, RequestStatus::Pending | RequestStatus::Manual)
}

pub(crate) fn handed(row: &RequestRow) -> Option<&RequestHanded> {
    row.shown.as_ref()?.handed.as_ref()
}

/// Whether the agent is still paused on the row: it waits, or the command handed to the user runs.
pub(crate) fn holds(row: &RequestRow) -> bool {
    waits(row) || (row.status == RequestStatus::Running && handed(row).is_some())
}

pub(crate) fn is_permission(row: &RequestRow) -> bool {
    row.kind.as_deref() == Some("permission")
}

/// The answer to a message-stream agent's prompt, for its workspace's session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptReply {
    pub ws: String,
    /// The chat command, as its route reads it.
    pub body: Value,
}

impl PromptReply {
    pub(crate) fn new(
        ws: &str,
        prompt: &PromptRef,
        choice: Choice,
        edited: Option<String>,
    ) -> Self {
        let verdict = match choice {
            Choice::Approve { .. } => "allow",
            Choice::Deny => "deny",
        };
        let body = json!({
            "type": "permission-reply",
            "request": prompt.request,
            "verdict": verdict,
        });
        let reply = Self {
            ws: ws.to_owned(),
            body,
        };

        match edited {
            Some(edited) => reply.with("command", edited),
            None => reply,
        }
    }

    pub(crate) fn with(mut self, field: &str, value: String) -> Self {
        if let Some(fields) = self.body.as_object_mut() {
            fields.insert(field.to_owned(), value.into());
        }

        self
    }
}

fn refused(row: &RequestRow, choice: Choice, whole: bool) -> Option<Refusal> {
    let Choice::Approve { workspace } = choice else {
        return None;
    };

    if row.status == RequestStatus::Manual {
        Some(Refusal::Sudo)
    } else if row.shown.is_none() {
        Some(Refusal::NoText)
    } else if !whole {
        Some(Refusal::NotWhole)
    } else if workspace && (is_permission(row) || row.prompt.is_some()) {
        Some(Refusal::PermissionOnce)
    } else if workspace && handed(row).is_some() {
        Some(Refusal::HandedOnce)
    } else if workspace && row.tainted {
        Some(Refusal::TaintedOnce)
    } else {
        None
    }
}

impl Inbox {
    pub fn choose(&mut self, row: &RequestRow, choice: Choice, whole: bool) -> Option<Refusal> {
        self.step = Step::Idle;
        if !waits(row) {
            return Some(Refusal::Stale);
        }
        if let Some(refusal) = refused(row, choice, whole) {
            return Some(refusal);
        }
        self.step = Step::Confirming {
            id: row.id.clone(),
            digest: row.digest.clone(),
            choice,
        };

        None
    }

    pub fn cancel(&mut self) {
        self.step = Step::Idle;
    }

    /// The choice awaiting confirmation.
    #[must_use]
    pub const fn pending(&self) -> Option<Choice> {
        match &self.step {
            Step::Confirming { choice, .. } => Some(*choice),
            Step::Idle => None,
        }
    }

    /// `model` is the list now. Success resets the state and returns the command to run.
    ///
    /// # Errors
    /// [`Refusal`]; the state resets except for `UnderAgent` and `NotAsked`.
    pub fn confirm(
        &mut self,
        model: &Requests,
        now_ms: u64,
        Seen { under_agent, whole }: Seen,
    ) -> Result<ActionCall, Refusal> {
        if under_agent {
            return Err(Refusal::UnderAgent);
        }
        let Step::Confirming { id, digest, choice } = self.step.clone() else {
            return Err(Refusal::NotAsked);
        };
        self.step = Step::Idle;
        let row = model
            .rows
            .iter()
            .find(|row| row.id == id && row.digest == digest && waits(row))
            .ok_or(Refusal::Stale)?;
        if row.status == RequestStatus::Pending && now_ms >= row.expires_at {
            return Err(Refusal::Expired);
        }
        if let Some(refusal) = refused(row, choice, whole) {
            return Err(refusal);
        }

        Ok(match choice {
            Choice::Approve { workspace } => request_approve_call(&id, &digest, workspace),
            Choice::Deny => request_deny_call(&id, &digest),
        })
    }
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::RequestShown;
    use pretty_assertions::assert_eq;

    use super::*;

    const ONCE: Choice = Choice::Approve { workspace: false };
    const ALWAYS: Choice = Choice::Approve { workspace: true };

    fn row(id: &str, digest: &str) -> RequestRow {
        RequestRow {
            id: id.to_owned(),
            ws: "ws1".to_owned(),
            argv: vec!["rm".to_owned()],
            cwd: "/work".to_owned(),
            why: "clean".to_owned(),
            tainted: false,
            taint: Vec::new(),
            created_at: 0,
            expires_at: 1000,
            timeout_ms: None,
            status: RequestStatus::Pending,
            digest: digest.to_owned(),
            kind: None,
            shown: Some(RequestShown {
                handed: None,
                heading: "command".to_owned(),
                argv: vec!["[0] rm".to_owned()],
                line: "rm".to_owned(),
                cwd: "/work".to_owned(),
                ws: "ws1".to_owned(),
                origin: Vec::new(),
                why: None,
                reaches: None,
                undo: None,
                waiting: None,
                script: None,
                refusal: None,
                more: Vec::new(),
            }),
            prompt: None,
        }
    }

    fn model(rows: Vec<RequestRow>) -> Requests {
        Requests {
            rows,
            decided: Vec::new(),
            rules: Vec::new(),
        }
    }

    #[test]
    fn a_decision_needs_a_choice_and_then_a_confirm() {
        let pending = row("abc", "d1");
        let all = model(vec![pending.clone()]);
        let mut inbox = Inbox::default();

        assert_eq!(
            inbox.confirm(
                &all,
                5,
                Seen {
                    under_agent: false,
                    whole: true
                }
            ),
            Err(Refusal::NotAsked)
        );
        assert_eq!(inbox.choose(&pending, ALWAYS, true), None);
        assert_eq!(
            inbox.confirm(
                &all,
                5,
                Seen {
                    under_agent: false,
                    whole: true
                }
            ),
            Ok(request_approve_call("abc", "d1", true))
        );
        assert_eq!(inbox.pending(), None);
    }

    #[test]
    fn what_cannot_be_approved_is_refused_by_name_and_can_still_be_denied() {
        let mut sudo = row("abc", "d1");
        sudo.status = RequestStatus::Manual;
        let mut prompt = row("abc", "d1");
        prompt.kind = Some("permission".to_owned());
        let mut tainted = row("abc", "d1");
        tainted.tainted = true;
        let mut bare = row("abc", "d1");
        bare.shown = None;
        let cases = [
            (&sudo, ONCE, true, Some(Refusal::Sudo)),
            (&prompt, ALWAYS, true, Some(Refusal::PermissionOnce)),
            (&prompt, ONCE, true, None),
            (&tainted, ALWAYS, true, Some(Refusal::TaintedOnce)),
            (&tainted, ONCE, true, None),
            (&bare, ONCE, true, Some(Refusal::NoText)),
            (&row("abc", "d1"), ONCE, false, Some(Refusal::NotWhole)),
            (&row("abc", "d1"), Choice::Deny, false, None),
            (&sudo, Choice::Deny, true, None),
        ];

        for (subject, choice, whole, want) in cases {
            assert_eq!(
                Inbox::default().choose(subject, choice, whole),
                want,
                "{choice:?} {want:?}"
            );
        }
    }

    #[test]
    fn an_approval_no_longer_whole_at_confirm_is_refused() {
        let pending = row("abc", "d1");
        let mut inbox = Inbox::default();
        assert_eq!(inbox.choose(&pending, ONCE, true), None);

        assert_eq!(
            inbox.confirm(
                &model(vec![pending]),
                5,
                Seen {
                    under_agent: false,
                    whole: false
                }
            ),
            Err(Refusal::NotWhole)
        );
    }

    #[test]
    fn an_agent_never_decides() {
        let pending = row("abc", "d1");
        let mut inbox = Inbox::default();
        assert_eq!(inbox.choose(&pending, ONCE, true), None);

        assert_eq!(
            inbox.confirm(
                &model(vec![pending]),
                5,
                Seen {
                    under_agent: true,
                    whole: true
                }
            ),
            Err(Refusal::UnderAgent)
        );
    }

    #[test]
    fn a_request_changed_since_it_was_shown_is_refused_and_the_choice_is_dropped() {
        let shown = row("abc", "d1");
        let mut decided = shown.clone();
        decided.status = RequestStatus::Done;

        for now in [vec![row("abc", "d2")], vec![decided], Vec::new()] {
            let mut inbox = Inbox::default();
            assert_eq!(inbox.choose(&shown, ONCE, true), None);

            assert_eq!(
                inbox.confirm(
                    &model(now),
                    5,
                    Seen {
                        under_agent: false,
                        whole: true
                    }
                ),
                Err(Refusal::Stale)
            );
            assert_eq!(inbox.pending(), None);
        }
    }

    #[test]
    fn a_request_past_its_time_is_refused() {
        let shown = row("abc", "d1");
        let mut inbox = Inbox::default();
        assert_eq!(inbox.choose(&shown, ONCE, true), None);

        assert_eq!(
            inbox.confirm(
                &model(vec![shown]),
                1000,
                Seen {
                    under_agent: false,
                    whole: true
                }
            ),
            Err(Refusal::Expired)
        );
    }
}
