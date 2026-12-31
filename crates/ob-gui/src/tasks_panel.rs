//! What the Tasks panel says: its count, and a row for each task and acceptance criterion.

use jiff::Timestamp;
use ob_gui_api::{Activity, Token};
use ob_proto::gui::{TaskKind, TaskResult, TaskRow, TaskStatus};

use crate::indicators::{clean, waits_on};
use crate::state_glyph::Glyph;

pub(crate) const UNPLANNED: &str = "The agent writes its list once you approve the plan.";

/// Each state is a shape as well as a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Done,
    InProgress,
    WaitingOnYou,
    WaitingOnOthers,
    NotStarted,
    Failed,
    Skipped,
}

impl State {
    pub(crate) const fn glyph(self) -> Glyph {
        match self {
            Self::Done => Glyph::Crate,
            Self::InProgress => Glyph::Wrench,
            Self::WaitingOnYou => Glyph::Wheel,
            Self::WaitingOnOthers => Glyph::Crew,
            Self::NotStarted => Glyph::Stack,
            Self::Failed => Glyph::Gear,
            Self::Skipped => Glyph::Bollards,
        }
    }

    pub(crate) const fn ink(self) -> Token {
        match self {
            Self::Done => Token::StatusDone,
            Self::InProgress => Token::InkBright,
            Self::WaitingOnYou | Self::WaitingOnOthers => Token::StatusAttention,
            Self::NotStarted | Self::Skipped => Token::InkMuted,
            Self::Failed => Token::StatusFailed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) state: State,
    pub(crate) title: String,
    pub(crate) note: Option<String>,
    /// What raised it; none for a task the agent added.
    pub(crate) from: Option<String>,
    /// An automated inbox message opened it: the row shows the inbox icon.
    pub(crate) automated: bool,
    /// The row the agent is on.
    pub(crate) current: bool,
    /// The state's drawing; it moves only on the row a busy agent is on.
    pub(crate) glyph: Glyph,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Body {
    Said(&'static str),
    Listed { tasks: Vec<Row>, criteria: Vec<Row> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Panel {
    /// Beside the title; empty until the list is read.
    pub(crate) head: String,
    pub(crate) body: Body,
}

/// `activity` is the workspace agent's; `now` times the row in progress.
pub(crate) fn panel(read: Option<&TaskStatus>, activity: Activity, now: Timestamp) -> Panel {
    let Some(status) = read else {
        return Panel {
            head: String::new(),
            body: Body::Said("Loading"),
        };
    };
    // a re-plan drops a task, so it is no longer part of the list
    let kept = || {
        status
            .all
            .iter()
            .filter(|task| task.result != Some(TaskResult::Obsolete))
    };
    let current = kept()
        .find(|task| task.result.is_none() && task.started_at.is_some())
        .map(|task| task.id);
    let rows = |criteria: bool| -> Vec<Row> {
        kept()
            .filter(|task| (task.kind == TaskKind::Ac) == criteria)
            .map(|task| {
                let turn = match current == Some(task.id) {
                    false => Turn::Elsewhere,
                    true if activity == Activity::Waiting => Turn::Asking,
                    true if activity == Activity::Busy => Turn::Working,
                    true => Turn::Stopped,
                };

                row(status, task, turn, now)
            })
            .collect()
    };
    let (tasks, criteria) = (rows(false), rows(true));
    let head = head(&tasks);
    let body = if tasks.is_empty() && criteria.is_empty() {
        Body::Said(UNPLANNED)
    } else {
        Body::Listed { tasks, criteria }
    };

    Panel { head, body }
}

/// Skipped tasks are in neither number.
fn head(tasks: &[Row]) -> String {
    let counted = tasks.iter().filter(|row| row.state != State::Skipped);
    let total = counted.clone().count();
    let done = counted.filter(|row| row.state == State::Done).count();

    match (done, total) {
        (_, 0) => "No tasks yet".to_owned(),
        _ if done == total => format!("All {total} done"),
        _ => format!("{done} of {total}"),
    }
}

/// Whether a row is the task in hand, and whether the agent waits on an answer there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Elsewhere,
    Working,
    Stopped,
    Asking,
}

fn row(status: &TaskStatus, task: &TaskRow, turn: Turn, now: Timestamp) -> Row {
    let note = task.note.as_deref().map(clean);
    let (state, note) = match task.result {
        Some(TaskResult::Done) => (State::Done, None),
        Some(TaskResult::Failed) => (State::Failed, note),
        Some(TaskResult::Blocked) => (State::WaitingOnOthers, note),
        Some(TaskResult::Skipped | TaskResult::Obsolete) => (State::Skipped, note),
        Some(TaskResult::Unknown) => (State::NotStarted, note),
        None if turn == Turn::Asking => (
            State::WaitingOnYou,
            Some("waiting for your answer".to_owned()),
        ),
        None => task.started_at.as_ref().map_or_else(
            || {
                let waiting = status.left.iter().find(|left| left.id == task.id);
                let note = waiting.and_then(|left| waits_on(status, &left.waiting_on));

                (State::NotStarted, note)
            },
            |started| (State::InProgress, elapsed(started, now)),
        ),
    };

    let glyph = match (state, turn) {
        (State::InProgress, Turn::Working) => Glyph::Torch,
        _ => state.glyph(),
    };

    Row {
        glyph,
        state,
        title: clean(&task.title),
        note,
        from: task
            .source
            .as_deref()
            .map(|source| origin(source, task.kind)),
        automated: task.automated,
        current: turn != Turn::Elsewhere,
    }
}

/// The words for a source's prefix: the watch's causes, a check, and the inbox categories.
const ORIGINS: [(&str, &str); 7] = [
    ("ci", "CI failure"),
    ("ci-failure", "CI failure"),
    ("check", "Check failure"),
    ("conflict", "Conflict"),
    ("retarget", "Retarget"),
    ("review", "Review comments"),
    ("review-feedback", "Review comments"),
];

/// A source with no known prefix is an inbox event's id, worded by the task's kind. Only a PR or a repo is named after it.
fn origin(source: &str, kind: TaskKind) -> String {
    let (prefix, rest) = source.split_once(':').unwrap_or((source, ""));
    let known = ORIGINS
        .iter()
        .find(|(held, _)| *held == prefix)
        .map(|(_, words)| *words);
    let named = match prefix {
        "check" => rest.split(':').next(),
        _ => Some(rest).filter(|rest| rest.contains('#')),
    };
    let words = known.unwrap_or(match kind {
        TaskKind::Ci => "CI failure",
        TaskKind::Conflict => "Conflict",
        TaskKind::Ack => "Message",
        TaskKind::Impl | TaskKind::Commit | TaskKind::Ac | TaskKind::Unknown => "Inbox",
    });

    named.filter(|_| known.is_some()).map_or_else(
        || words.to_owned(),
        |named| format!("{words} · {}", clean(named)),
    )
}

fn elapsed(started: &str, now: Timestamp) -> Option<String> {
    let started: Timestamp = started.parse().ok()?;
    let millis = now.duration_since(started).as_millis();

    Some(ob_time::age::SECONDS.unsigned_ms(u64::try_from(millis).unwrap_or_default()))
}

#[cfg(test)]
#[path = "tasks_panel_tests.rs"]
mod tests;
