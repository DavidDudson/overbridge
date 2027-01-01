use std::collections::{BTreeMap, BTreeSet, VecDeque};

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_gui_views::{Span, ViewLine};

use crate::form::Form;
use crate::prompts::{Answer, Pending, Prompt, Question, Reply};

/// Oldest first.
#[derive(Debug, Default)]
pub struct PromptPane {
    queue: VecDeque<Pending>,
    /// What the front questions have so far; `None` until first touched.
    form: Option<Form>,
    /// A row among the options of every question.
    cursor: usize,
    replies: VecDeque<Reply>,
    /// Answered here but still reported as waiting.
    answered: BTreeSet<String>,
    /// Picks of waiting requests not at the front, or sent and perhaps refused.
    kept: BTreeMap<String, Form>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Permission,
    Questions,
    Plan,
}

impl PromptPane {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, pending: Pending) {
        if self.queue.iter().any(|queued| queued.id == pending.id) {
            return;
        }
        self.queue.push_back(pending);
    }

    /// Makes the queue what `waiting` still asks, oldest first, leaving out what was answered here. True when the queue changed.
    pub fn sync(&mut self, waiting: &[Pending]) -> bool {
        self.answered
            .retain(|id| waiting.iter().any(|pending| pending.id == *id));
        let queue: VecDeque<Pending> = waiting
            .iter()
            .filter(|pending| !self.answered.contains(&pending.id))
            .cloned()
            .collect();
        if queue == self.queue {
            return false;
        }
        let front = queue.front().map(|pending| pending.id.as_str());
        if front != self.front() {
            if let Some((old, form)) = self.front().map(str::to_owned).zip(self.form.take()) {
                self.kept.insert(old, form);
            }
            self.form = front.and_then(|id| self.kept.remove(id));
            self.cursor = 0;
        }
        self.kept
            .retain(|id, _| waiting.iter().any(|pending| pending.id == *id));
        self.queue = queue;

        true
    }

    /// An answer that did not arrive: the next `sync` asks it again.
    pub fn forget(&mut self, id: &str) {
        self.answered.remove(id);
    }

    /// The id of what is asked now.
    #[must_use]
    pub fn front(&self) -> Option<&str> {
        self.queue.front().map(|pending| pending.id.as_str())
    }

    /// The question number keys pick in.
    #[must_use]
    pub fn current(&self) -> Option<usize> {
        row_at(&self.form()?, self.cursor).map(|(question, _)| question)
    }

    /// Picks or, on a pick-any question, flips `option` of `question`.
    pub fn pick(&mut self, question: usize, option: usize) {
        let Some(form) = self.form() else {
            return;
        };
        self.cursor =
            first_row(&form, question).map_or(self.cursor, |row| row.saturating_add(option));
        self.form = Some(form.with_toggled(question, option));
    }

    /// Fills in the suggested picks.
    pub fn fill(&mut self) {
        self.form = self.form().map(Form::with_suggestions);
    }

    /// Sends once every question has an answer.
    pub fn send(&mut self) {
        if let Some(answers) = self.form().and_then(|form| form.answers()) {
            self.answer(Answer::Answered(answers));
        }
    }

    /// Sends, leaving each open question to the agent.
    pub fn send_leaving_rest(&mut self) {
        if let Some(form) = self.form() {
            self.answer(Answer::Answered(form.answers_leaving_rest()));
        }
    }

    /// Keeps the workspace `waiting`.
    #[must_use]
    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    /// Oldest first, each once.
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

    /// The front prompt's questions with what they have so far.
    #[must_use]
    pub fn form(&self) -> Option<Form> {
        match &self.queue.front()?.prompt {
            Prompt::Questions(questions) => Some(
                self.form
                    .clone()
                    .unwrap_or_else(|| Form::new(questions.clone())),
            ),
            Prompt::Permission { .. } | Prompt::Plan(_) => None,
        }
    }

    /// The user's own words for `question`.
    pub fn write(&mut self, question: usize, text: &str) {
        self.form = self.form().map(|form| form.with_own(question, text));
    }

    /// One reply in words to all the questions waiting at the front.
    pub fn reply_in_words(&mut self, text: &str) {
        let text = text.trim();
        if self.kind() == Some(Kind::Questions) && !text.is_empty() {
            self.answer(Answer::Replied(text.to_owned()));
        }
    }

    fn answer(&mut self, answer: Answer) {
        if let Some(done) = self.queue.pop_front() {
            if let Some(form) = self.form.take() {
                self.kept.insert(done.id.clone(), form);
            }
            self.answered.insert(done.id.clone());
            self.replies.push_back(Reply {
                id: done.id,
                answer,
            });
        }
        self.form = self
            .front()
            .map(str::to_owned)
            .and_then(|id| self.kept.remove(&id));
        self.cursor = 0;
    }

    fn move_cursor(&mut self, delta: isize) {
        let last = self
            .form()
            .map_or(0, |form| rows(&form).count().saturating_sub(1));
        self.cursor = self.cursor.saturating_add_signed(delta).min(last);
    }

    fn toggle(&mut self) {
        let Some(form) = self.form() else {
            return;
        };
        if let Some((question, option)) = row_at(&form, self.cursor) {
            self.form = Some(form.with_toggled(question, option));
        }
    }

    /// Picks by number in the question under the cursor; a pick-one question then hands on to the next.
    fn number(&mut self, option: usize) {
        let Some(form) = self.form() else {
            return;
        };
        let Some((question, _)) = row_at(&form, self.cursor) else {
            return;
        };
        let Some(asked) = form.questions().get(question) else {
            return;
        };
        if option >= asked.options.len() {
            return;
        }
        let multi = asked.multi;
        let form = form.with_toggled(question, option);
        let next = if multi {
            None
        } else {
            first_row(&form, question.saturating_add(1))
        };
        self.cursor = next
            .or_else(|| first_row(&form, question).map(|first| first.saturating_add(option)))
            .unwrap_or(self.cursor);
        self.form = Some(form);
    }

    /// Takes the row under the cursor for an unanswered pick-one question, then sends once every
    /// question has an answer, else moves to the first one without.
    fn commit(&mut self) {
        let Some(form) = self.form() else {
            return;
        };
        // A question asked alone takes the row under the cursor even over an earlier mark.
        let alone = form.questions().len() == 1;
        let form = match row_at(&form, self.cursor) {
            Some((question, option))
                if (alone || !form.answered(question))
                    && form.own(question).is_empty()
                    && form
                        .questions()
                        .get(question)
                        .is_some_and(|asked| !asked.multi) =>
            {
                form.with_toggled(question, option)
            }
            _other => form,
        };
        if let Some(answers) = form.answers() {
            self.answer(Answer::Answered(answers));
            return;
        }
        let open = (0..form.questions().len()).find(|question| !form.answered(*question));
        self.cursor = open
            .and_then(|question| first_row(&form, question))
            .unwrap_or(self.cursor);
        self.form = Some(form);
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

    /// Empty when nothing waits.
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
                Token::InkMuted,
            ));
        }

        out
    }

    fn question_lines(&self) -> Vec<ViewLine> {
        let Some(form) = self.form() else {
            return Vec::new();
        };
        let cursor = row_at(&form, self.cursor);

        form.questions()
            .iter()
            .enumerate()
            .flat_map(|(index, asked)| one_question(&form, index, asked, cursor))
            .collect()
    }
}

/// Each option of each question, as `(question, option)`.
fn rows(form: &Form) -> impl Iterator<Item = (usize, usize)> + '_ {
    form.questions()
        .iter()
        .enumerate()
        .flat_map(|(question, asked)| {
            (0..asked.options.len()).map(move |option| (question, option))
        })
}

fn row_at(form: &Form, row: usize) -> Option<(usize, usize)> {
    rows(form).nth(row)
}

fn first_row(form: &Form, question: usize) -> Option<usize> {
    rows(form).position(|(found, _)| found == question)
}

fn one_question(
    form: &Form,
    index: usize,
    asked: &Question,
    cursor: Option<(usize, usize)>,
) -> Vec<ViewLine> {
    let head = ViewLine {
        spans: vec![
            Span::new(format!("? {}: ", asked.header), Token::InkBright),
            Span::new(asked.text.as_str(), Token::Ink),
        ],
        selected: false,
    };
    let options = asked.options.iter().enumerate().map(|(option, choice)| {
        let mark = match (asked.multi, form.picked(index, option)) {
            (true, true) => "[x]",
            (true, false) => "[ ]",
            (false, true) => "(*)",
            (false, false) => "( )",
        };
        let number = option.saturating_add(1);
        let mut line = ViewLine::plain(format!("  {number} {mark} {}", choice.name()), Token::Ink);
        if choice.suggested() {
            line.spans
                .push(Span::new(" (Claude would pick this)", Token::InkBright));
        }
        if !choice.description.is_empty() {
            line.spans.push(Span::new(
                format!(" - {}", choice.description),
                Token::InkMuted,
            ));
        }
        line.selected = cursor == Some((index, option));
        line
    });
    let own = Some(form.own(index))
        .filter(|own| !own.is_empty())
        .map(|own| ViewLine::plain(format!("  Own words: {own}"), Token::Ink));

    std::iter::once(head).chain(options).chain(own).collect()
}

fn permission_lines(tool: &str, target: &str, denial: Option<&str>) -> Vec<ViewLine> {
    let mut out = vec![ViewLine {
        spans: vec![
            Span::new("Allow ", Token::Ink),
            Span::new(tool, Token::InkBright),
            Span::new(format!(" {target}?"), Token::Ink),
        ],
        selected: false,
    }];
    if let Some(reason) = denial {
        out.extend(
            reason
                .lines()
                .map(|line| ViewLine::plain(format!("  {line}"), Token::StatusAttention)),
        );
    }
    out
}

fn plan_lines(plan: &str) -> Vec<ViewLine> {
    let mut out = vec![ViewLine::plain("Plan", Token::InkBright)];
    out.extend(
        plan.lines()
            .map(|line| ViewLine::plain(format!("  {line}"), Token::Ink)),
    );

    out
}

impl Pane<Vec<ViewLine>> for PromptPane {
    fn title(&self) -> String {
        match self.kind() {
            Some(Kind::Permission) => "Permission",
            Some(Kind::Questions) => "Question",
            Some(Kind::Plan) => "Plan",
            None => "Prompt",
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
                    " " => self.toggle(),
                    "enter" => self.commit(),
                    "f" => self.fill(),
                    "r" => self.send_leaving_rest(),
                    other => match other.parse::<usize>() {
                        Ok(number @ 1..=9) => self.number(number.saturating_sub(1)),
                        _not_an_option => return KeyOutcome::Ignored,
                    },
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
    use crate::form::LEFT_TO_CLAUDE;

    use super::*;

    fn answered(pairs: &[(&str, &str)]) -> Answer {
        Answer::Answered(
            pairs
                .iter()
                .map(|(question, answer)| ((*question).to_owned(), (*answer).to_owned()))
                .collect(),
        )
    }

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
    fn questions_show_together_and_send_as_one_answer() {
        let mut pane = PromptPane::new();
        pane.push(ask(
            "q1",
            &json!([
                { "header": "Pick", "question": "One?", "options": [{ "label": "a" }, { "label": "b (Recommended)", "description": "bee" }] },
                { "header": "Many", "question": "Some?", "multiSelect": true, "options": [{ "label": "x" }, { "label": "y" }, { "label": "z" }] }
            ]),
        ));
        assert!(pane.waiting());
        assert_eq!(
            texts(&mut pane),
            [
                "? Pick: One?",
                "  1 ( ) a",
                "  2 ( ) b (Claude would pick this) - bee",
                "? Many: Some?",
                "  1 [ ] x",
                "  2 [ ] y",
                "  3 [ ] z",
            ]
        );

        press(&mut pane, &["2", "1", "2"]);
        assert_eq!(pane.take_reply(), None);
        press(&mut pane, &["enter"]);

        assert_eq!(
            pane.take_reply(),
            Some(Reply {
                id: "q1".to_owned(),
                answer: answered(&[("One?", "b (Recommended)"), ("Some?", "x, y")]),
            })
        );
        assert!(!pane.waiting());
        assert_eq!(pane.take_reply(), None);
    }

    #[test]
    fn picks_are_filled_the_rest_left_or_the_lot_replied_to_in_words() {
        let questions = json!([
            { "question": "One?", "options": [{ "label": "a (Recommended)" }] },
            { "question": "Two?", "options": [{ "label": "b" }] }
        ]);
        let mut pane = PromptPane::new();
        for id in ["q1", "q2", "q3"] {
            pane.push(ask(id, &questions));
        }

        press(&mut pane, &["f", "r"]);
        pane.reply_in_words(" neither ");
        pane.write(0, "mine");
        press(&mut pane, &["r"]);

        let replies: Vec<Answer> = std::iter::from_fn(|| pane.take_reply())
            .map(|reply| reply.answer)
            .collect();
        assert_eq!(
            replies,
            [
                answered(&[("One?", "a (Recommended)"), ("Two?", LEFT_TO_CLAUDE)]),
                Answer::Replied("neither".to_owned()),
                answered(&[("One?", "mine"), ("Two?", LEFT_TO_CLAUDE)]),
            ]
        );
    }

    #[test]
    fn a_sync_keeps_picks_and_never_asks_an_answered_question_again() {
        let question = json!([{ "question": "One?", "options": [{ "label": "a" }] }]);
        let waiting = [ask("q1", &question), ask("q2", &question)];
        let mut pane = PromptPane::new();

        assert!(pane.sync(&waiting[..1]));
        pane.pick(0, 0);
        assert!(pane.sync(&waiting));
        pane.send();
        assert!(!pane.sync(&waiting));
        assert_eq!(pane.front(), Some("q2"));
        pane.write(0, "mine");
        pane.forget("q1");
        assert!(pane.sync(&waiting));
        assert_eq!(pane.front(), Some("q1"));
        assert!(pane.form().is_some_and(|form| form.picked(0, 0)));
        pane.send();
        assert!(pane.form().is_some_and(|form| form.own(0) == "mine"));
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
            Some(answered(&[("One?", "c")]))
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
            Some(answered(&[("Some?", "x")]))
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
                ..call
            },
            None,
        ));

        assert_eq!(
            texts(&mut pane),
            [
                "Allow Bash git push?",
                "  blocked by the guard",
                "  ask with: overbridge request",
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
        assert_eq!(pane.title(), "Prompt");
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

        assert_eq!(pane.title(), "Plan");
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
