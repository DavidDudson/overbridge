use std::collections::{HashMap, HashSet};
use std::ops::Range;

use gpui::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, ScrollHandle,
    SharedString, StatefulInteractiveElement as _, Styled as _, WeakEntity, div, px, rgb,
};
use ob_gui_api::metrics::{space, text};
use ob_gui_api::{Theme, Token};
use ob_gui_chat::{
    Block, ChatEvent, EditAt, Group, Kind, Pending, Sum, Tool, Transcript, edit_at, first_error,
    group, own_error, rows, stays_when_folded, sum, summary, turns,
};
use serde::Deserialize;

use crate::fonts::Typeset as _;
use crate::orchestrator::Facts;
use crate::orchestrator_question::Asked;
use crate::shell::Shell;
use crate::shell::output_side::{self, Output};
use crate::shell::sdk_jump;
use crate::thread::message::{Author, Message};
use crate::thread::tool_call::{Outcome, ToolCall};
use crate::thread::turn::TurnLines;
use ob_gui_api::control_ids::TOOL_CALL_TOGGLE;

const SHOWN: usize = 100;
const AGENT: &str = "Claude Code";

#[derive(Deserialize)]
struct Read {
    events: Vec<ChatEvent>,
    /// The last lines of each running command, by its call.
    #[serde(default)]
    tails: HashMap<String, String>,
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
    /// Folds or unfolds the turn starting at this block.
    Turn(String),
}

/// The last `SHOWN` rows of a turn: cut after grouping, so a long run keeps its first call and its totals.
fn latest_rows(blocks: &[Block]) -> Vec<Range<usize>> {
    let mut all = rows(blocks);
    let older = all.len().saturating_sub(SHOWN);

    all.split_off(older)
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
    fn shared(group: &Group, calls: &[Block]) -> Self {
        let outcome = match (group.running, group.failed) {
            (true, 0) => Outcome::Live("running".into()),
            (true, failed) => Outcome::Live(format!("running \u{b7} {failed} failed").into()),
            (false, 0) => Outcome::Done(None),
            (false, failed) => Outcome::Failed(format!("{failed} failed").into()),
        };
        let verb = match group.kind {
            Kind::Edit => "Edit",
            Kind::Read => "Read",
        };

        Self {
            verb: verb.to_owned(),
            reason: group.title.clone(),
            argument: group.count.clone(),
            outcome,
            changed: ((group.added, group.removed) != (0, 0))
                .then_some((group.added, group.removed)),
            error: calls
                .iter()
                .find_map(|block| match block {
                    Block::Tool(tool) if tool.failed => Some(Self::of(tool).error),
                    Block::Tool(_)
                    | Block::User { .. }
                    | Block::Assistant { .. }
                    | Block::Thinking { .. }
                    | Block::Error { .. }
                    | Block::Note { .. } => None,
                })
                .unwrap_or_default(),
        }
    }

    fn of(tool: &Tool) -> Self {
        if tool.name == "REPL" {
            return Self::script(tool);
        }
        let reason = clean(&tool.reason);
        let argument = short_path(&clean(tool.input.lines().next().unwrap_or_default()));
        let argument = if argument == reason {
            String::new()
        } else {
            argument
        };
        let inside = (!tool.children.is_empty()).then(|| counted(tool.children.len(), "call"));
        let argument: Vec<String> = Some(argument)
            .filter(|argument| !argument.is_empty())
            .into_iter()
            .chain(inside)
            .collect();
        Self {
            verb: clean(&tool.name),
            argument: argument.join(" \u{b7} "),
            reason,
            outcome: match (&tool.output, tool.failed) {
                (None, _) => Outcome::Live("running".into()),
                (Some(_), true) => Outcome::Failed("failed".into()),
                (Some(output), false) => {
                    // an edit's line counts already say what it did
                    let lines = output.lines().count();
                    Outcome::Done(
                        (tool.changed.is_none() && lines > 0)
                            .then(|| counted(lines, "line").into()),
                    )
                }
            },
            changed: tool.changed,
            // A child that failed does not make its caller's row an error.
            error: own_error(tool).map_or_else(String::new, clean),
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

fn counted(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}

/// A long path keeps its end, which names the file.
fn short_path(argument: &str) -> String {
    let parts: Vec<&str> = argument.split('/').collect();
    match parts.as_slice() {
        ["", _, _, .., folder, file] if !argument.contains(' ') => {
            format!("\u{2026}/{folder}/{file}")
        }
        _ => argument.to_owned(),
    }
}

/// A folded turn's counts and its failures, apart so failures stand out.
fn outcome_words(turn: &Sum<'_>) -> (String, String) {
    let calls = (turn.calls > 0).then(|| counted(turn.calls, "call"));
    let lines = ((turn.added, turn.removed) != (0, 0))
        .then(|| format!("+{} \u{2212}{}", turn.added, turn.removed));
    let counts: Vec<String> = calls.into_iter().chain(lines).collect();
    let failed = (turn.failed > 0).then(|| format!("{} failed", turn.failed));

    (counts.join(" \u{b7} "), failed.unwrap_or_default())
}

fn first_line(words: &str) -> String {
    clean(words.trim().lines().next().unwrap_or_default())
}

#[derive(Default)]
pub(crate) struct OrchestratorThread {
    body: String,
    transcript: Transcript,
    tails: HashMap<String, String>,
    waiting: Vec<Pending>,
    terminal: bool,
    seen: bool,
    open: HashSet<(String, bool)>,
    all: HashSet<String>,
    /// Earlier turns opened, by `turn_key`: the tail drops old blocks, so places shift.
    unfolded: HashSet<String>,
    sent: Option<String>,
    scroll: ScrollHandle,
    pub(crate) facts: Facts,
    /// The workspace whose SDK view this is; none for `@root`.
    of: Option<String>,
}

/// The first id the agent gave in the turn, else what was asked.
fn turn_key(turn: &[Block]) -> String {
    turn.iter()
        .find_map(|block| match block {
            Block::Assistant { id, .. } | Block::Thinking { id, .. } => Some(id.clone()),
            Block::Tool(tool) => Some(tool.id.clone()),
            Block::User { .. } | Block::Error { .. } | Block::Note { .. } => None,
        })
        .unwrap_or_else(|| sum(turn).asked.to_owned())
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
        self.tails = read.tails;
        self.body = body;
        if at_end {
            self.scroll.scroll_to_bottom();
        }

        true
    }

    /// What a stub window's state lines say of the thread: the latest turn's rows, less grouped calls.
    pub(crate) fn facts(&self) -> impl Iterator<Item = String> {
        let blocks = self.transcript.blocks();
        let latest = turns(blocks)
            .pop()
            .and_then(|range| blocks.get(range))
            .unwrap_or_default();

        latest_rows(latest)
            .into_iter()
            .filter_map(|row| latest.get(row))
            .filter(|row| group(row).is_none())
            .filter_map(<[Block]>::first)
            .filter_map(|block| match block {
                Block::User { text } => Some(format!("user {}", clean(text))),
                Block::Assistant { text, .. } => Some(format!("agent {}", clean(text))),
                Block::Tool(tool) => Some(format!(
                    "call {} {}",
                    clean(&tool.name),
                    clean(&tool.reason)
                )),
                Block::Thinking { .. } | Block::Error { .. } | Block::Note { .. } => None,
            })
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
        // only `@root` takes an answer from its thread
        let asked = Asked::pending(blocks).filter(|_| self.of.is_none());
        let settled = blocks.len().saturating_sub(usize::from(asked.is_some()));
        let ranges = turns(blocks.get(..settled).unwrap_or_default());
        let older = ranges.len().saturating_sub(SHOWN);
        let latest = ranges.len().saturating_sub(1);
        let turns = ranges
            .into_iter()
            .enumerate()
            .skip(older)
            .flat_map(|(at, range)| self.one_turn(range, at == latest, theme, shell));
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

    /// The latest turn whole; an earlier one as two lines, over its blocks once opened.
    fn one_turn(
        &self,
        range: Range<usize>,
        latest: bool,
        theme: &Theme,
        shell: &WeakEntity<Shell>,
    ) -> Vec<AnyElement> {
        let from = range.start;
        let blocks = self.transcript.blocks();
        let key = blocks.get(range.clone()).map_or_else(String::new, turn_key);
        let open = latest || self.unfolded.contains(&key);
        let folded = (!latest)
            .then(|| blocks.get(range.clone()))
            .flatten()
            // a turn of notes alone has nothing to fold
            .filter(|turn| !turn.iter().all(stays_when_folded))
            .map(|turn| self.folded((from, key), &sum(turn), theme, shell));
        let shown = blocks
            .get(range.clone())
            .filter(|_| open)
            .unwrap_or_default();
        let whole = latest_rows(shown).into_iter().filter_map(|row| {
            let index = from.saturating_add(row.start);
            let row = shown.get(row)?;
            match group(row) {
                Some(group) => Some(self.group(&group, row, theme, shell).into_any_element()),
                None => self.block(index, row.first()?, theme, shell),
            }
        });
        // the notes a closed turn keeps in sight
        let kept = range
            .filter(|&index| !open && blocks.get(index).is_some_and(stays_when_folded))
            .filter_map(|index| self.block(index, blocks.get(index)?, theme, shell));

        folded.into_iter().chain(whole).chain(kept).collect()
    }

    fn folded(
        &self,
        (from, key): (usize, String),
        turn: &Sum<'_>,
        theme: &Theme,
        shell: &WeakEntity<Shell>,
    ) -> AnyElement {
        let asked = first_line(turn.asked);
        let asked = if asked.is_empty() {
            "Before your first message".to_owned()
        } else {
            asked
        };
        let (counts, failed) = outcome_words(turn);
        let (shell, of) = (shell.clone(), self.of.clone());

        TurnLines::new(
            SharedString::from(format!("turn-lines-{from}")),
            (asked, first_line(turn.said)),
            theme,
            move |_, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.in_thread(of.as_deref(), Press::Turn(key.clone()), cx);
                });
            },
        )
        .outcome(counts, failed)
        .into_any_element()
    }

    fn block(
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
            Block::Note { text: words } => Some(
                div()
                    .typeset(text::READING)
                    .text_color(rgb(theme.color(Token::InkMuted).hex()))
                    .child(*words)
                    .into_any_element(),
            ),
        }
    }

    /// One row over the calls that share it.
    fn group(
        &self,
        group: &Group,
        calls: &[Block],
        theme: &Theme,
        shell: &WeakEntity<Shell>,
    ) -> ToolCall {
        let id = format!("group:{}", group.first);
        let row = Row::shared(group, calls);
        let mut call = ToolCall::new(
            SharedString::from(id.clone()),
            row.verb,
            row.argument,
            row.outcome,
            theme,
        )
        .reason(row.reason)
        .error(row.error)
        .nested(
            calls
                .iter()
                .skip(calls.len().saturating_sub(SHOWN))
                .filter_map(|block| self.single(block, theme, shell))
                .collect(),
        )
        // a running group stays one row too
        .open(self.open.contains(&(id.clone(), true)));
        if let Some((added, removed)) = row.changed {
            call = call.changed(added, removed);
        }
        let (shell, of) = (shell.clone(), self.of.clone());

        call.on_press(TOOL_CALL_TOGGLE, move |open, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.in_thread(of.as_deref(), Press::Open(id.clone(), open), cx);
            });
        })
    }

    /// The calls among `blocks`, those of one kind sharing a row.
    fn calls(&self, blocks: &[Block], theme: &Theme, shell: &WeakEntity<Shell>) -> Vec<ToolCall> {
        rows(blocks)
            .into_iter()
            .filter_map(|row| {
                let row = blocks.get(row)?;
                if let Some(group) = group(row) {
                    return Some(self.group(&group, row, theme, shell));
                }
                self.single(row.first()?, theme, shell)
            })
            .collect()
    }

    /// The row of one block that is a call, never shared again: a group nests these.
    fn single(&self, block: &Block, theme: &Theme, shell: &WeakEntity<Shell>) -> Option<ToolCall> {
        match block {
            Block::Tool(tool) => Some(self.call(tool, theme, shell)),
            Block::User { .. }
            | Block::Assistant { .. }
            | Block::Thinking { .. }
            | Block::Error { .. }
            | Block::Note { .. } => None,
        }
    }

    fn call(&self, tool: &Tool, theme: &Theme, shell: &WeakEntity<Shell>) -> ToolCall {
        let row = Row::of(tool);
        let nested = self.calls(&tool.children, theme, shell);
        // the calls of a subagent stay under its one row until asked for
        let subagent = tool.name != "REPL" && !tool.children.is_empty();
        let output = tool
            .output
            .as_deref()
            .or_else(|| self.tails.get(&tool.id).map(String::as_str));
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
        .output(clean(output.unwrap_or_default()))
        .all(self.all.contains(&tool.id))
        .nested(nested);
        if let Some((added, removed)) = row.changed {
            call = call.changed(added, removed);
        }
        if let Some(of) = &self.of
            && tool.changed.is_some()
            && edit_at(self.transcript.blocks(), &tool.id).is_some()
        {
            call = sdk_jump::offer(call, of, &tool.id, shell);
        }
        if subagent {
            call = call.open(false);
        }
        for open in [true, false] {
            if self.open.contains(&(tool.id.clone(), open)) {
                call = call.open(open);
            }
        }
        let (toggled, expanded) = (shell.clone(), shell.clone());
        let (first, second) = (tool.id.clone(), tool.id.clone());
        let (of, shown) = (self.of.clone(), self.of.clone());

        // a finished command's output is read beside the chat, not in it
        if let Some(ws) = &self.of
            && tool.name == "Bash"
            && tool.output.is_some()
            && tool.children.is_empty()
        {
            return output_side::offer(call.open(false), ws, &tool.id, shell);
        }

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

    /// What the output pane shows of the call `id`.
    pub(crate) fn output(&self, id: &str) -> Option<Output> {
        let call = ob_gui_chat::tool(self.transcript.blocks(), id)?;
        let text = call
            .output
            .as_deref()
            .or_else(|| self.tails.get(&call.id).map(String::as_str))?;
        let row = Row::of(call);
        let elapsed = call.millis.map(ob_time::duration::brief_millis);
        let word = call.failed.then(|| "failed".to_owned());
        let status: Vec<String> = elapsed.into_iter().chain(word).collect();
        let bash = call.name == "Bash";
        let command = if bash { call.input.clone() } else { row.reason };
        let text = text.lines().map(clean).collect::<Vec<_>>().join("\n");

        Some(Output {
            rerun: bash
                .then(|| output_side::rerun(&command, call.failed, &text))
                .flatten(),
            command: clean(&command),
            status: status.join(", "),
            failed: call.failed,
            text,
        })
    }

    /// Whether the call `id` has output the pane can show.
    pub(crate) fn has_output(&self, id: &str) -> bool {
        ob_gui_chat::tool(self.transcript.blocks(), id)
            .is_some_and(|call| call.output.is_some() || self.tails.contains_key(&call.id))
    }

    /// The newest finished command or script.
    pub(crate) fn last_command(&self) -> Option<String> {
        ob_gui_chat::last_command(self.transcript.blocks()).map(|call| call.id.clone())
    }

    pub(crate) fn edit_at(&self, id: &str) -> Option<EditAt<'_>> {
        edit_at(self.transcript.blocks(), id)
    }

    pub(crate) fn press(&mut self, press: Press) {
        match press {
            Press::Turn(key) => {
                if !self.unfolded.remove(&key) {
                    self.unfolded.insert(key);
                }
            }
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
    fn a_call_row_leads_with_its_reason_and_keeps_the_files_name() {
        let events = r#"{"events":[
            {"type":"tool-start","id":"b","name":"Bash","input":"make test","reason":"Run the tests"},
            {"type":"tool-end","id":"b","output":"a\nb"},
            {"type":"tool-start","id":"e","name":"Edit","input":"/srv/ws/app/src/lib.rs"},
            {"type":"tool-end","id":"e","output":"Exit code 1\nnot found","failed":true}
        ]}"#;
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(events.to_owned()));

        let got: Vec<_> = thread
            .transcript
            .blocks()
            .iter()
            .filter_map(|block| match block {
                Block::Tool(tool) => Some(Row::of(tool)),
                Block::User { .. }
                | Block::Assistant { .. }
                | Block::Thinking { .. }
                | Block::Error { .. }
                | Block::Note { .. } => None,
            })
            .map(|row| {
                let done = match &row.outcome {
                    Outcome::Done(words) => words.clone().unwrap_or_default().to_string(),
                    Outcome::Failed(words) => words.to_string(),
                    Outcome::Live(_) | Outcome::Waiting(_) | Outcome::Passed(_) => String::new(),
                };
                (row.reason, row.argument, done, row.error)
            })
            .collect();

        let row = |reason: &str, argument: &str, done: &str, error: &str| {
            (
                reason.to_owned(),
                argument.to_owned(),
                done.to_owned(),
                error.to_owned(),
            )
        };
        assert_eq!(
            got,
            [
                row("Run the tests", "make test", "2 lines", ""),
                row("", "\u{2026}/src/lib.rs", "failed", "not found"),
            ]
        );
    }

    #[test]
    fn a_subagent_row_counts_its_calls_and_a_read_keeps_the_tails() {
        let events = r#"{"events":[
            {"type":"tool-start","id":"a","name":"Agent","input":"search"},
            {"type":"tool-start","id":"r","parent":"a","name":"Read","input":"f"},
            {"type":"tool-start","id":"g","parent":"a","name":"Grep","input":"fn"}
        ],"tails":{"a":"line"}}"#;
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(events.to_owned()));
        let Some(Block::Tool(tool)) = thread.transcript.blocks().first() else {
            panic!("no call");
        };

        let row = Row::of(tool);

        assert_eq!(
            (
                row.argument.as_str(),
                thread.tails.get("a").map(String::as_str)
            ),
            ("search \u{b7} 2 calls", Some("line"))
        );
    }

    #[test]
    fn a_run_longer_than_the_cap_stays_one_row_from_its_first_call() {
        let calls: Vec<String> = (0..=SHOWN)
            .map(|id| format!(r#"{{"type":"tool-start","id":"{id}","name":"Edit","input":"a"}}"#))
            .collect();
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(format!(r#"{{"events":[{}]}}"#, calls.join(","))));

        let shown = latest_rows(thread.transcript.blocks());

        assert_eq!(shown, vec![0..101]);
    }

    #[test]
    fn edits_of_two_files_draw_as_one_row_with_their_totals() {
        let events = r#"{"events":[
            {"type":"tool-start","id":"1","name":"Edit","input":"/w/a.rs"},
            {"type":"detail","id":"1","changed":[3,1]},
            {"type":"tool-end","id":"1"},
            {"type":"tool-start","id":"2","name":"Edit","input":"/w/b.rs"},
            {"type":"detail","id":"2","changed":[2,0]},
            {"type":"tool-end","id":"2","output":"Exit code 1\nnot found","failed":true}
        ]}"#;
        let mut thread = OrchestratorThread::default();
        thread.apply(Ok(events.to_owned()));
        let Some(shared) = group(thread.transcript.blocks()) else {
            panic!("no group");
        };

        let row = Row::shared(&shared, thread.transcript.blocks());

        assert_eq!(
            (
                row.reason.as_str(),
                row.argument.as_str(),
                row.changed,
                row.error.as_str()
            ),
            ("Edited 2 files", "2 edits", Some((5, 1)), "not found")
        );
    }

    #[test]
    fn a_folded_turn_counts_its_failures_apart() {
        let turn = Sum {
            calls: 2,
            failed: 1,
            added: 3,
            ..Sum::default()
        };

        assert_eq!(
            outcome_words(&turn),
            (
                "2 calls \u{b7} +3 \u{2212}0".to_owned(),
                "1 failed".to_owned()
            )
        );
    }

    #[test]
    fn control_bytes_never_reach_the_window() {
        assert_eq!(clean("a\u{1b}[31m\tb\n"), "a[31m\tb\n");
    }
}
