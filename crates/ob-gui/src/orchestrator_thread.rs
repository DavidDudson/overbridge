use std::collections::HashSet;

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_chat::{Block, ChatEvent, Pending, Tool, Transcript, first_error, summary};
use serde::Deserialize;

use crate::fonts::Typeset as _;
use crate::orchestrator::Facts;
use crate::orchestrator_question::Asked;
use crate::shell::Shell;
use crate::thread::message::{Author, Message};
use crate::thread::tool_call::{Outcome, ToolCall};
use ob_gui_api::control_ids::TOOL_CALL_TOGGLE;

const SHOWN: usize = 100;
const AGENT: &str = "Claude Code";

#[derive(Deserialize)]
struct Read {
    events: Vec<ChatEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answering {
    Ignored,
    Failed,
    Answered,
    Typing,
}

/// A press on a call's row, by the call's id.
pub(crate) enum Press {
    Open(String, bool),
    All(String),
}

/// What a call's closed row says.
struct Row {
    verb: String,
    reason: String,
    argument: String,
    outcome: Outcome,
    changed: Option<(u32, u32)>,
    error: String,
}

impl Row {
    fn of(tool: &Tool) -> Self {
        if tool.name == "REPL" {
            return Self::script(tool);
        }
        Self {
            verb: clean(&tool.name),
            reason: String::new(),
            argument: clean(tool.input.lines().next().unwrap_or_default()),
            outcome: match (&tool.output, tool.failed) {
                (None, _) => Outcome::Live("running".into()),
                (Some(_), true) => Outcome::Failed("failed".into()),
                (Some(_), false) => Outcome::Done(None),
            },
            changed: tool.changed,
            error: String::new(),
        }
    }

    /// Its reason and what its calls did, never its code.
    fn script(tool: &Tool) -> Self {
        let did = summary(tool);
        let elapsed = tool.millis.map(ob_time::duration::brief_millis);
        let failed = tool.failed || did.failed > 0;
        let outcome = match (&tool.output, failed) {
            (None, _) => Outcome::Live("running".into()),
            (Some(_), true) => {
                Outcome::Failed(elapsed.unwrap_or_else(|| "failed".to_owned()).into())
            }
            (Some(_), false) => Outcome::Done(elapsed.map(Into::into)),
        };
        let reason = clean(tool.input.lines().next().unwrap_or_default());

        Self {
            verb: "Run".to_owned(),
            reason: if reason.is_empty() {
                "Ran a script".to_owned()
            } else {
                reason
            },
            argument: did.words(),
            outcome,
            changed: ((did.added, did.removed) != (0, 0)).then_some((did.added, did.removed)),
            error: first_error(tool).map_or_else(String::new, clean),
        }
    }
}

#[derive(Default)]
pub(crate) struct OrchestratorThread {
    body: String,
    transcript: Transcript,
    waiting: Vec<Pending>,
    terminal: bool,
    seen: bool,
    open: HashSet<(String, bool)>,
    all: HashSet<String>,
    sent: Option<String>,
    scroll: ScrollHandle,
    pub(crate) facts: Facts,
    /// The workspace whose SDK view this is; none for `@root`.
    of: Option<String>,
}

pub(crate) fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| matches!(ch, '\n' | '\t') || !ch.is_control())
        .collect()
}

impl OrchestratorThread {
    pub(crate) fn of(ws: &str) -> Self {
        Self {
            of: Some(ws.to_owned()),
            ..Self::default()
        }
    }

    /// The pending question's text, while one waits for an answer.
    pub(crate) fn question(&self) -> Option<String> {
        Asked::pending(self.transcript.blocks())?
            .questions
            .first()
            .map(|asked| clean(&asked.text))
    }

    pub(crate) fn apply(&mut self, body: Result<String, String>) -> bool {
        let Ok(body) = body else { return false };
        if body == self.body {
            return false;
        }
        let Ok(read) = serde_json::from_str::<Read>(&body) else {
            return false;
        };
        let at_end =
            f32::from(self.scroll.offset().y) + f32::from(self.scroll.max_offset().y) <= 1.;
        self.waiting = Pending::waiting_questions(&read.events);
        let mut transcript = Transcript::new();
        for event in read.events {
            transcript.apply(event);
        }
        self.seen |= !transcript.blocks().is_empty();
        self.transcript = transcript;
        self.body = body;
        if at_end {
            self.scroll.scroll_to_bottom();
        }

        true
    }

    /// The questions the session still waits on.
    pub(crate) fn waiting(&self) -> &[Pending] {
        &self.waiting
    }

    pub(crate) const fn has_thread(&self) -> bool {
        self.seen
    }

    pub(crate) const fn shown(&self) -> bool {
        !self.terminal && self.has_thread()
    }

    pub(crate) const fn show_terminal(&mut self, terminal: bool) {
        self.terminal = terminal;
    }

    pub(crate) fn choose(&mut self, number: usize, send: impl FnOnce(&str) -> bool) -> Answering {
        let Some(asked) = Asked::pending(self.transcript.blocks()) else {
            return Answering::Ignored;
        };
        let Some(last) = asked.numbers() else {
            return Answering::Ignored;
        };
        if !(1..=last).contains(&number) || self.sent.as_ref() == Some(&asked.id) {
            return Answering::Ignored;
        }
        if !send(&number.to_string()) {
            return Answering::Failed;
        }
        if number == last {
            return Answering::Typing;
        }
        self.sent = Some(asked.id);

        Answering::Answered
    }

    pub(crate) fn render(&self, theme: &Theme, shell: &WeakEntity<Shell>) -> AnyElement {
        let blocks = self.transcript.blocks();
        let first = blocks.len().saturating_sub(SHOWN);
        // only `@root` takes an answer from its thread
        let asked = Asked::pending(blocks).filter(|_| self.of.is_none());
        let settled = blocks.len().saturating_sub(usize::from(asked.is_some()));
        let turns = blocks
            .iter()
            .enumerate()
            .take(settled)
            .skip(first)
            .filter_map(|(index, block)| self.turn(index, block, theme, shell));
        let question =
            asked.map(|asked| asked.render(self.sent.as_ref() == Some(&asked.id), theme, shell));

        div()
            .id("orchestrator-thread")
            .debug_selector(|| "orchestrator-thread".to_owned())
            .size_full()
            .flex()
            .flex_col()
            .gap(px(f32::from(space::S8)))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(turns)
            .children(question)
            .into_any_element()
    }

    fn turn(
        &self,
        index: usize,
        block: &Block,
        theme: &Theme,
        shell: &WeakEntity<Shell>,
    ) -> Option<AnyElement> {
        let id = SharedString::from(format!("orchestrator-turn-{index}"));
        let message = |author, words: &str| {
            Message::new(id.clone(), author, "", clean(words), theme).into_any_element()
        };
        match block {
            Block::User { text } => Some(message(Author::You, text)),
            Block::Assistant { text, .. } => Some(message(Author::Agent(AGENT.into()), text)),
            Block::Tool(tool) => Some(self.call(tool, theme, shell).into_any_element()),
            Block::Error { text: words } => Some(
                div()
                    .typeset(text::READING)
                    .text_color(rgb(theme.color(Token::StatusFailed).hex()))
                    .child(clean(words))
                    .into_any_element(),
            ),
            Block::Thinking { .. } => None,
        }
    }

    fn call(&self, tool: &Tool, theme: &Theme, shell: &WeakEntity<Shell>) -> ToolCall {
        let row = Row::of(tool);
        let nested = tool
            .children
            .iter()
            .filter_map(|block| match block {
                Block::Tool(child) => Some(self.call(child, theme, shell)),
                Block::User { .. }
                | Block::Assistant { .. }
                | Block::Thinking { .. }
                | Block::Error { .. } => None,
            })
            .collect();
        let mut call = ToolCall::new(
            SharedString::from(tool.id.clone()),
            row.verb,
            row.argument,
            row.outcome,
            theme,
        )
        .reason(row.reason)
        .script(clean(tool.script.as_deref().unwrap_or_default()))
        .error(row.error)
        .output(clean(tool.output.as_deref().unwrap_or_default()))
        .all(self.all.contains(&tool.id))
        .nested(nested);
        if let Some((added, removed)) = row.changed {
            call = call.changed(added, removed);
        }
        for open in [true, false] {
            if self.open.contains(&(tool.id.clone(), open)) {
                call = call.open(open);
            }
        }
        let (toggled, expanded) = (shell.clone(), shell.clone());
        let (first, second) = (tool.id.clone(), tool.id.clone());
        let (of, shown) = (self.of.clone(), self.of.clone());

        call.on_press(TOOL_CALL_TOGGLE, move |open, _, cx| {
            let _gone = toggled.update(cx, |shell, cx| {
                shell.in_thread(of.as_deref(), Press::Open(first.clone(), open), cx);
            });
        })
        .on_show_all(move |_, _, cx| {
            let _gone = expanded.update(cx, |shell, cx| {
                shell.in_thread(shown.as_deref(), Press::All(second.clone()), cx);
            });
        })
    }

    pub(crate) fn press(&mut self, press: Press) {
        match press {
            Press::Open(id, open) => {
                self.open.remove(&(id.clone(), !open));
                self.open.insert((id, open));
            }
            Press::All(id) => {
                self.all.insert(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    const SAID: &str = r#"{"events":[{"type":"user","text":"hi"}]}"#;

    #[test]
    fn the_thread_shows_once_there_is_one_and_the_terminal_is_one_call_away() {
        let mut thread = OrchestratorThread::default();
        let shown = [
            (
                thread.apply(Ok(r#"{"events":[]}"#.to_owned())),
                thread.shown(),
            ),
            (thread.apply(Ok(SAID.to_owned())), thread.shown()),
            (thread.apply(Ok(SAID.to_owned())), thread.shown()),
            (thread.apply(Err("down".to_owned())), thread.shown()),
            (thread.apply(Ok("nonsense".to_owned())), thread.shown()),
        ];
        thread.show_terminal(true);

        assert_eq!(
            (shown, thread.shown(), thread.has_thread()),
            (
                [
                    (true, false),
                    (true, true),
                    (false, true),
                    (false, true),
                    (false, true)
                ],
                false,
                true
            )
        );
    }

    #[test]
    fn an_emptied_thread_stays_on_screen() {
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(SAID.to_owned()));
        thread.apply(Ok(r#"{"events":[]}"#.to_owned()));

        assert!(thread.shown());
    }

    #[test]
    fn a_number_answers_the_pending_question_once() {
        let asked = r#"{"events":[{"type":"tool-start","id":"q1","name":"AskUserQuestion","input":"{\"questions\":[{\"question\":\"Go?\",\"options\":[{\"label\":\"Yes\"},{\"label\":\"No\"}]}]}"}]}"#;
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(asked.to_owned()));
        let mut typed = String::new();
        let mut choose = |thread: &mut OrchestratorThread, number, up| {
            thread.choose(number, |keys| {
                typed.push_str(keys);
                up
            })
        };

        let got = [
            choose(&mut thread, 0, true),
            choose(&mut thread, 4, true),
            choose(&mut thread, 3, true),
            choose(&mut thread, 2, false),
            choose(&mut thread, 2, true),
            choose(&mut thread, 1, true),
        ];

        assert_eq!(
            (got, typed.as_str()),
            (
                [
                    Answering::Ignored,
                    Answering::Ignored,
                    Answering::Typing,
                    Answering::Failed,
                    Answering::Answered,
                    Answering::Ignored
                ],
                "322"
            )
        );
    }

    #[test]
    fn a_closed_script_row_says_why_and_what_but_never_the_code() {
        let events = r#"{"events":[
            {"type":"tool-start","id":"r","name":"REPL","input":""},
            {"type":"detail","id":"r","script":"await secretCode()"},
            {"type":"tool-start","id":"b","parent":"r","name":"Bash","input":"ls"},
            {"type":"tool-end","id":"b","output":"Exit code 1\nno such file","failed":true},
            {"type":"tool-end","id":"r","output":"done"},
            {"type":"detail","id":"r","millis":14000}
        ]}"#;
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(events.to_owned()));
        let Some(Block::Tool(tool)) = thread.transcript.blocks().first() else {
            panic!("no call");
        };

        let row = Row::of(tool);

        assert_eq!(
            (
                row.reason.as_str(),
                row.argument.as_str(),
                row.error.as_str()
            ),
            ("Ran a script", "1 command \u{b7} 1 failed", "no such file")
        );
        assert!(matches!(row.outcome, Outcome::Failed(elapsed) if elapsed == "14s"));
    }

    #[test]
    fn control_bytes_never_reach_the_window() {
        assert_eq!(clean("a\u{1b}[31m\tb\n"), "a[31m\tb\n");
    }
}
