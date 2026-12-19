//! The prompt pane: the oldest unanswered prompt, answered with the keyboard, built for `ob_gui_api::Pane`.

use std::collections::{BTreeSet, VecDeque};

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_gui_views::{Span, ViewLine};

use crate::prompts::{Answer, Pending, Prompt, Question, Reply};

/// The prompts waiting on the user, oldest first.
#[derive(Debug, Default)]
pub struct PromptPane {
    queue: VecDeque<Pending>,
    /// The question being answered, for a `Prompt::Questions`.
    step: usize,
    cursor: usize,
    marked: BTreeSet<usize>,
    picked: Vec<Vec<usize>>,
    replies: VecDeque<Reply>,
}

/// Which keys a prompt takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Permission,
    Questions,
    Plan,
}

impl PromptPane {
    /// An empty pane.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a prompt behind those already waiting.
    pub fn push(&mut self, pending: Pending) {
        if self.queue.iter().any(|queued| queued.id == pending.id) {
            return;
        }
        self.queue.push_back(pending);
    }

    /// Whether the agent is waiting on the user, which keeps the workspace `waiting`.
    #[must_use]
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The oldest answer the user gave that was not taken yet, once.
    pub fn take_reply(&mut self) -> Option<Reply> {
        self.replies.pop_front()
    }

    fn kind(&self) -> Option<Kind> {
        Some(match self.queue.front()?.prompt {
            Prompt::Permission { .. } => Kind::Permission,
            Prompt::Questions(_) => Kind::Questions,
            Prompt::Plan(_) => Kind::Plan,
        })
    }

    fn question(&self) -> Option<&Question> {
        match &self.queue.front()?.prompt {
            Prompt::Questions(questions) => questions.get(self.step),
            Prompt::Permission { .. } | Prompt::Plan(_) => None,
        }
    }

    fn answer(&mut self, answer: Answer) {
        if let Some(done) = self.queue.pop_front() {
            self.replies.push_back(Reply {
                id: done.id,
                answer,
            });
        }
        self.step = 0;
        self.cursor = 0;
        self.marked.clear();
        self.picked.clear();
    }

    fn mark(&mut self) {
        let Some(multi) = self.question().map(|question| question.multi) else {
            return;
        };
        if multi && self.marked.remove(&self.cursor) {
            return;
        }
        if !multi {
            self.marked.clear();
        }
        self.marked.insert(self.cursor);
    }

    fn move_cursor(&mut self, delta: isize) {
        let last = self
            .question()
            .map_or(0, |question| question.options.len().saturating_sub(1));
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    /// Takes the marked options as this question's answer and moves on; the last question answers the prompt.
    fn commit(&mut self) {
        let Some(multi) = self.question().map(|question| question.multi) else {
            return;
        };
        if !multi {
            self.marked.clear();
            self.marked.insert(self.cursor);
        }
        if self.marked.is_empty() {
            return;
        }
        let chosen: Vec<usize> = std::mem::take(&mut self.marked).into_iter().collect();
        self.picked.push(chosen);
        self.step = self.step.saturating_add(1);
        self.cursor = 0;
        let total = match self.queue.front().map(|pending| &pending.prompt) {
            Some(Prompt::Questions(questions)) => questions.len(),
            Some(Prompt::Permission { .. } | Prompt::Plan(_)) | None => return,
        };
        if self.step >= total {
            let picked = std::mem::take(&mut self.picked);
            self.answer(Answer::Picked(picked));
        }
    }

    fn decide(&mut self, name: &str, yes: Answer, no: Answer, confirm: &[&str]) -> KeyOutcome {
        if name == "y" || confirm.contains(&name) {
            self.answer(yes);
        } else if name == "n" || name == "escape" {
            self.answer(no);
        } else {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    /// The lines of the oldest prompt; empty when nothing waits.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let Some(front) = self.queue.front() else {
            return Vec::new();
        };
        let mut out = match &front.prompt {
            Prompt::Permission {
                tool,
                target,
                denial,
            } => permission_lines(tool, target, denial.as_deref()),
            Prompt::Plan(plan) => plan_lines(plan),
            Prompt::Questions(_) => self.question_lines(),
        };
        if self.queue.len() > 1 {
            out.push(ViewLine::plain(
                format!("{} more waiting", self.queue.len().saturating_sub(1)),
                Token::MutedForeground,
            ));
        }

        out
    }

    fn question_lines(&self) -> Vec<ViewLine> {
        let Some(question) = self.question() else {
            return Vec::new();
        };
        let total = match self.queue.front().map(|pending| &pending.prompt) {
            Some(Prompt::Questions(questions)) => questions.len(),
            Some(Prompt::Permission { .. } | Prompt::Plan(_)) | None => 0,
        };
        let progress = if total > 1 {
            format!(" ({}/{total})", self.step.saturating_add(1))
        } else {
            String::new()
        };
        let mut out = vec![ViewLine {
            spans: vec![
                Span::new(format!("? {}{progress}: ", question.header), Token::Accent),
                Span::new(question.text.as_str(), Token::Foreground),
            ],
            selected: false,
        }];
        for (index, option) in question.options.iter().enumerate() {
            let mark = match (question.multi, self.marked.contains(&index)) {
                (true, true) => "[x]",
                (true, false) => "[ ]",
                (false, true) => "(*)",
                (false, false) => "( )",
            };
            let mut line = ViewLine::plain(format!("  {mark} {}", option.label), Token::Foreground);
            if !option.description.is_empty() {
                line.spans.push(Span::new(
                    format!(" - {}", option.description),
                    Token::MutedForeground,
                ));
            }
            line.selected = index == self.cursor;
            out.push(line);
        }
        let hint = if question.multi {
            "space marks, enter confirms"
        } else {
            "enter picks"
        };
        out.push(ViewLine::plain(hint, Token::MutedForeground));

        out
    }
}

fn permission_lines(tool: &str, target: &str, denial: Option<&str>) -> Vec<ViewLine> {
    let mut out = vec![ViewLine {
        spans: vec![
            Span::new("Allow ", Token::Foreground),
            Span::new(tool, Token::Accent),
            Span::new(format!(" {target}?"), Token::Foreground),
        ],
        selected: false,
    }];
    if let Some(reason) = denial {
        out.extend(
            reason
                .lines()
                .map(|line| ViewLine::plain(format!("  {line}"), Token::Warning)),
        );
    }
    out.push(ViewLine::plain(
        "y allows, n denies",
        Token::MutedForeground,
    ));

    out
}

fn plan_lines(plan: &str) -> Vec<ViewLine> {
    let mut out = vec![ViewLine::plain("Plan", Token::Accent)];
    out.extend(
        plan.lines()
            .map(|line| ViewLine::plain(format!("  {line}"), Token::Foreground)),
    );
    out.push(ViewLine::plain(
        "y or enter approves, n rejects",
        Token::MutedForeground,
    ));

    out
}

impl Pane<Vec<ViewLine>> for PromptPane {
    fn title(&self) -> String {
        match self.kind() {
            Some(Kind::Permission) => "permission",
            Some(Kind::Questions) => "question",
            Some(Kind::Plan) => "plan",
            None => "prompt",
        }
        .to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        match self.kind() {
            None => KeyOutcome::Ignored,
            Some(Kind::Permission) => self.decide(&name, Answer::Allow, Answer::Deny, &[]),
            Some(Kind::Plan) => self.decide(&name, Answer::Approve, Answer::Reject, &["enter"]),
            Some(Kind::Questions) => {
                match name.as_str() {
                    "down" | "j" => self.move_cursor(1),
                    "up" | "k" => self.move_cursor(-1),
                    " " => self.mark(),
                    "enter" => self.commit(),
                    _other => return KeyOutcome::Ignored,
                }

                KeyOutcome::Consumed
            }
        }
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use crate::cards::ToolCall;

    use super::*;

    fn ask(id: &str, questions: &serde_json::Value) -> Pending {
        let call = ToolCall {
            id: id.to_owned(),
            name: "AskUserQuestion".to_owned(),
            input: json!({ "questions": questions }),
            response: None,
            failed: false,
        };
        Pending::from_call(&call).unwrap_or_else(|| Pending::permission(&call, None))
    }

    fn press(pane: &mut PromptPane, names: &[&str]) {
        for name in names {
            let key = Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(pane.key(&key), KeyOutcome::Consumed, "key {name}");
        }
    }

    fn texts(pane: &mut PromptPane) -> Vec<String> {
        pane.view().iter().map(ViewLine::text).collect()
    }

    #[test]
    fn questions_are_answered_in_order_with_single_and_multi_picks() {
        let mut pane = PromptPane::new();
        pane.push(ask(
            "q1",
            &json!([
                { "header": "Pick", "question": "One?", "options": [{ "label": "a" }, { "label": "b", "description": "bee" }] },
                { "header": "Many", "question": "Some?", "multiSelect": true, "options": [{ "label": "x" }, { "label": "y" }, { "label": "z" }] }
            ]),
        ));
        assert!(pane.waiting());
        assert_eq!(
            texts(&mut pane),
            [
                "? Pick (1/2): One?",
                "  ( ) a",
                "  ( ) b - bee",
                "enter picks"
            ]
        );

        press(&mut pane, &["down", "enter"]);
        press(&mut pane, &[" ", "down", " ", " ", "down", " ", "enter"]);

        assert_eq!(
            pane.take_reply(),
            Some(Reply {
                id: "q1".to_owned(),
                answer: Answer::Picked(vec![vec![1], vec![0, 2]]),
            })
        );
        assert!(!pane.waiting());
        assert_eq!(pane.take_reply(), None);
    }

    #[test]
    fn a_single_question_answers_with_the_row_under_the_cursor() {
        let mut pane = PromptPane::new();
        pane.push(ask(
            "q1",
            &json!([{ "question": "One?", "options": [{ "label": "a" }, { "label": "b" }, { "label": "c" }] }]),
        ));

        press(&mut pane, &[" ", "down", "down", "enter"]);

        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Picked(vec![vec![2]]))
        );
    }

    #[test]
    fn answers_given_before_the_shell_takes_them_are_all_kept_and_a_repeat_push_is_ignored() {
        let call = ToolCall {
            id: "p1".to_owned(),
            name: "Bash".to_owned(),
            input: json!({ "command": "ls" }),
            response: None,
            failed: false,
        };
        let other = ToolCall {
            id: "p2".to_owned(),
            ..call.clone()
        };
        let mut pane = PromptPane::new();
        pane.push(Pending::permission(&call, None));
        pane.push(Pending::permission(&call, None));
        pane.push(Pending::permission(&other, None));

        press(&mut pane, &["y", "n"]);

        let ids: Vec<(String, Answer)> = std::iter::from_fn(|| pane.take_reply())
            .map(|reply| (reply.id, reply.answer))
            .collect();
        assert_eq!(
            ids,
            [
                ("p1".to_owned(), Answer::Allow),
                ("p2".to_owned(), Answer::Deny)
            ]
        );
    }

    #[test]
    fn a_multi_question_needs_a_mark_before_enter_moves_on() {
        let mut pane = PromptPane::new();
        pane.push(ask(
            "q1",
            &json!([{ "question": "Some?", "multiSelect": true, "options": [{ "label": "x" }] }]),
        ));

        press(&mut pane, &["enter"]);
        assert_eq!(pane.take_reply(), None);
        press(&mut pane, &[" ", "enter"]);

        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Picked(vec![vec![0]]))
        );
    }

    #[test]
    fn a_permission_shows_the_guard_reason_inline_and_answers_by_key() {
        let call = ToolCall {
            id: "p1".to_owned(),
            name: "Bash".to_owned(),
            input: json!({ "command": "git push" }),
            response: None,
            failed: false,
        };
        let mut pane = PromptPane::new();
        pane.push(Pending::permission(
            &call,
            Some("blocked by the guard\nask with: overbridge request"),
        ));
        pane.push(Pending::permission(
            &ToolCall {
                id: "p2".to_owned(),
                ..call.clone()
            },
            None,
        ));

        assert_eq!(
            texts(&mut pane),
            [
                "Allow Bash git push?",
                "  blocked by the guard",
                "  ask with: overbridge request",
                "y allows, n denies",
                "1 more waiting"
            ]
        );
        press(&mut pane, &["n"]);
        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Deny)
        );
        press(&mut pane, &["y"]);
        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Allow)
        );
        assert_eq!(pane.title(), "prompt");
    }

    #[test]
    fn a_plan_is_approved_with_enter_or_rejected_with_escape() {
        let plan = |id: &str| {
            Pending::from_call(&ToolCall {
                id: id.to_owned(),
                name: "ExitPlanMode".to_owned(),
                input: json!({ "plan": "step one\nstep two" }),
                response: None,
                failed: false,
            })
        };
        let mut pane = PromptPane::new();
        for id in ["a", "b"] {
            if let Some(pending) = plan(id) {
                pane.push(pending);
            }
        }

        assert_eq!(pane.title(), "plan");
        press(&mut pane, &["enter"]);
        press(&mut pane, &["escape"]);

        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Approve)
        );
        assert_eq!(
            pane.take_reply().map(|reply| reply.answer),
            Some(Answer::Reject)
        );
        let other = Key {
            name: "q".to_owned(),
            modifiers: Modifiers::CTRL,
        };
        assert_eq!(pane.key(&other), KeyOutcome::Ignored);
    }
}
