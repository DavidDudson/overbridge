use std::collections::HashSet;

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_chat::{Block, ChatEvent, Tool, Transcript};
use serde::Deserialize;

use crate::fonts::Typeset as _;
use crate::shell::Shell;
use crate::thread::message::{Author, Message};
use crate::thread::tool_call::{Outcome, ToolCall};

const SHOWN: usize = 100;
const AGENT: &str = "Claude Code";

#[derive(Deserialize)]
struct Read {
    events: Vec<ChatEvent>,
}

#[derive(Default)]
pub(crate) struct OrchestratorThread {
    body: String,
    transcript: Transcript,
    terminal: bool,
    seen: bool,
    open: HashSet<(String, bool)>,
    all: HashSet<String>,
    scroll: ScrollHandle,
}

fn clean(text: &str) -> String {
    text.chars()
        .filter(|ch| matches!(ch, '\n' | '\t') || !ch.is_control())
        .collect()
}

impl OrchestratorThread {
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

    pub(crate) const fn has_thread(&self) -> bool {
        self.seen
    }

    pub(crate) const fn shown(&self) -> bool {
        !self.terminal && self.has_thread()
    }

    pub(crate) const fn show_terminal(&mut self, terminal: bool) {
        self.terminal = terminal;
    }

    pub(crate) fn render(&self, theme: &Theme, shell: &WeakEntity<Shell>) -> AnyElement {
        let blocks = self.transcript.blocks();
        let first = blocks.len().saturating_sub(SHOWN);
        let turns = blocks
            .iter()
            .enumerate()
            .skip(first)
            .filter_map(|(index, block)| self.turn(index, block, theme, shell));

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
        let outcome = match (&tool.output, tool.failed) {
            (None, _) => Outcome::Live("running".into()),
            (Some(_), true) => Outcome::Failed("failed".into()),
            (Some(_), false) => Outcome::Done(None),
        };
        let argument = clean(tool.input.lines().next().unwrap_or_default());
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
            clean(&tool.name),
            argument,
            outcome,
            theme,
        )
        .output(clean(tool.output.as_deref().unwrap_or_default()))
        .all(self.all.contains(&tool.id))
        .nested(nested);
        for open in [true, false] {
            if self.open.contains(&(tool.id.clone(), open)) {
                call = call.open(open);
            }
        }
        let (toggled, expanded) = (shell.clone(), shell.clone());
        let (first, second) = (tool.id.clone(), tool.id.clone());

        call.on_toggle(move |open, _, cx| {
            let _gone = toggled.update(cx, |shell, cx| {
                shell.thread.set_open(first.clone(), open);
                cx.notify();
            });
        })
        .on_show_all(move |_, _, cx| {
            let _gone = expanded.update(cx, |shell, cx| {
                shell.thread.all.insert(second.clone());
                cx.notify();
            });
        })
    }

    fn set_open(&mut self, id: String, open: bool) {
        self.open.remove(&(id.clone(), !open));
        self.open.insert((id, open));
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
    fn control_bytes_never_reach_the_window() {
        assert_eq!(clean("a\u{1b}[31m\tb\n"), "a[31m\tb\n");
    }
}
