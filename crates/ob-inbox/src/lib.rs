//! What reaches a workspace's inbox and the task each event opens.
//!
//! The event goes to `ob_fs::inbox`, the task to the workspace's `state.json` record; the two locks are never held together.

use std::io::ErrorKind;
use std::path::Path;
use std::time::SystemTime;

use ob_fs::inbox::{self, Once};
use ob_fs::{LockPolicy, Pace, UpdateError, update_json_then};
use ob_history::store::file_for;
use ob_proto::Extra;
use ob_proto::gui::TaskCounts;
use ob_proto::history::{HistoryRecord, TasksRecord};
use ob_proto::state::{Task, TaskComment, TaskKind};
use ob_task::New;
use ob_time::iso_text;
use serde_json::{Value, json};

mod ship;
pub mod store;
#[cfg(test)]
mod tests;

pub use ship::{VERIFIED_SHIP, peek_unread, take_unread};
pub use store::{Label, Notice, Sender};

/// Max characters of a one-line title.
const TITLE_MAX: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raise {
    /// Events with the same source share one task.
    pub source: String,
    pub kind: TaskKind,
    pub title: String,
    /// The person did not send what asks for it.
    pub automated: bool,
}

#[must_use]
pub fn kind_of(category: &str) -> Option<TaskKind> {
    match category {
        "conflict" => Some(TaskKind::Conflict),
        "ci-failure" => Some(TaskKind::Ci),
        "review-feedback" | "message" | "agent-done" => Some(TaskKind::Ack),
        "next-stack" => Some(TaskKind::Impl),
        _ => None,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TaskError {
    #[error("no workspace '{0}'")]
    NoWorkspace(String),
    #[error("state.json tasks: {0}")]
    BadTasks(#[source] serde_json::Error),
    #[error("{0}")]
    Refused(String),
    #[error("state.json: {0}")]
    State(String),
}

/// # Errors
/// The list is not of the shape this build reads.
pub fn tasks_of(record: &Value) -> Result<Vec<Task>, TaskError> {
    record.get("tasks").map_or_else(
        || Ok(Vec::new()),
        |tasks| serde_json::from_value(tasks.clone()).map_err(TaskError::BadTasks),
    )
}

/// A failed append is dropped, the change being made already. Plain append: cutting a full file could drop a concurrent writer's line.
fn keep_counts(meta: &Path, ws: &str, counts: TaskCounts, at: u64) {
    let line = HistoryRecord::Tasks(Box::new(TasksRecord {
        at,
        counts,
        extra: Extra::new(),
    }));

    drop(ob_fs::append(
        &file_for(&meta.join("history"), ws),
        &[&line],
    ));
}

/// A refusal writes nothing. Counts that moved are recorded under the same lock as of `at`, so history keeps the order of changes.
///
/// # Errors
/// There is no such workspace, `change` refused, or the state file was not written.
pub fn change_tasks<Out>(
    meta: &Path,
    ws: &str,
    pace: &impl Pace,
    at: u64,
    change: impl FnOnce(&mut Vec<Task>) -> Result<Out, String>,
) -> Result<Out, TaskError> {
    let done = update_json_then(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        pace,
        || json!({"version": 1, "workspaces": {}}),
        (
            |state: &mut Value| {
                let record = state
                    .get_mut("workspaces")
                    .and_then(|all| all.get_mut(ws))
                    .filter(|record| record.is_object())
                    .ok_or_else(|| TaskError::NoWorkspace(ws.to_owned()))?;
                let mut tasks = tasks_of(record)?;
                let before = ob_task::counts(&ob_task::status(ws, &tasks));
                let out = change(&mut tasks).map_err(TaskError::Refused)?;
                let after = ob_task::counts(&ob_task::status(ws, &tasks));
                let tasks = serde_json::to_value(tasks).map_err(TaskError::BadTasks)?;

                if let Some(record) = record.as_object_mut() {
                    record.insert("tasks".to_owned(), tasks);
                }

                Ok::<_, TaskError>((out, (after != before).then_some(after)))
            },
            |(_, moved): &(Out, Option<TaskCounts>)| {
                if let Some(counts) = moved {
                    keep_counts(meta, ws, *counts, at);
                }
            },
        ),
    );

    done.map(|(out, _)| out).map_err(|err| match err {
        UpdateError::Aborted(why) => why,
        UpdateError::Fs(fault) => TaskError::State(fault.to_string()),
    })
}

/// An orchestration tab has an inbox and no record.
fn record_of(meta: &Path, ws: &str) -> Result<Option<Value>, TaskError> {
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(TaskError::State(err.to_string())),
    };
    let state: Value =
        serde_json::from_str(&text).map_err(|err| TaskError::State(err.to_string()))?;

    Ok(state.get("workspaces").and_then(|all| all.get(ws)).cloned())
}

fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("an inbox event");

    line.chars().take(TITLE_MAX).collect()
}

fn millis(pace: &impl Pace) -> u64 {
    pace.now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Opens or reopens the tasks `asked`.
///
/// # Errors
/// The state file was not read or not written.
pub fn raise(meta: &Path, ws: &str, asked: &[Raise], pace: &impl Pace) -> Result<(), TaskError> {
    if asked.is_empty() || record_of(meta, ws)?.is_none() {
        return Ok(());
    }
    let ms = millis(pace);
    let now = iso_text(ms);

    change_tasks(meta, ws, pace, ms, |tasks| {
        for one in asked {
            let title = title_of(&one.title);
            let new = New {
                title: &title,
                kind: one.kind.clone(),
                after: &[],
            };
            ob_task::raise(tasks, &one.source, &new, &now)
                .and_then(|id| ob_task::set_automated(tasks, id, one.automated))
                .map_err(|why| why.to_string())?;
        }

        Ok(())
    })
}

/// Puts the posted comments of PR `at` (`owner/name#n`) on its triage task.
///
/// That task is the one the watch's review cause raises. Answers what it holds now, or none when the workspace has no
/// record to hold it yet.
///
/// # Errors
/// The state file was not read or not written.
pub fn file_comments(
    meta: &Path,
    ws: &str,
    at: &str,
    comments: &[TaskComment],
    pace: &impl Pace,
) -> Result<Option<Vec<TaskComment>>, TaskError> {
    let Some(record) = record_of(meta, ws)? else {
        return Ok(None);
    };
    let source = format!("review:{at}");
    let held = |tasks: &[Task]| {
        tasks
            .iter()
            .find(|task| task.source.as_deref() == Some(source.as_str()))
            .map(|task| task.comments.clone())
    };

    // nothing new: leave the state file alone, this runs on every watch tick
    if let Some(on_task) = held(&tasks_of(&record)?)
        && comments
            .iter()
            .all(|new| on_task.iter().any(|old| old.id == new.id))
    {
        return Ok(Some(on_task));
    }
    let ms = millis(pace);
    let now = iso_text(ms);
    let title = format!("triage the review comments on {at}");

    change_tasks(meta, ws, pace, ms, |tasks| {
        ob_task::file_comments(tasks, &source, &title, comments, &now)
            .map_err(|why| why.to_string())?;
        let id = tasks
            .iter()
            .find(|task| task.source.as_deref() == Some(source.as_str()))
            .map(|task| task.id);
        if let Some(id) = id {
            ob_task::set_automated(tasks, id, true).map_err(|why| why.to_string())?;
        }

        Ok(held(tasks))
    })
}

/// A watch task opens no task here: its causes do.
#[must_use]
pub fn push(meta: &Path, ws: &str, notice: Notice, body: &str, pace: &impl Pace) -> bool {
    store::push(meta, ws, notice, body, pace)
        .is_some_and(|id| ask(meta, ws, (notice, body), id, pace))
}

/// [`push`] for a watch message about `groups`, which supersedes the older ones it says again.
#[must_use]
pub fn push_grouped(
    meta: &Path,
    ws: &str,
    (notice, body, fresh): (Notice, &str, bool),
    groups: &[String],
    pace: &impl Pace,
) -> bool {
    let push = if fresh {
        store::push_fresh
    } else {
        store::push
    };

    push(meta, ws, notice, body, pace).is_some_and(|id| {
        // the message is stored: without its group it only stays beside the older ones
        let _grouped = inbox::regroup(meta, ws, &id, groups, pace);

        ask(meta, ws, (notice, body), id, pace)
    })
}

/// [`push`] for the message a person typed or pressed in a frontend, signing a ship request ([`store::push_typed`]).
/// A frontend an agent runs signs nothing: its key presses are the agent's.
#[must_use]
pub fn push_typed(meta: &Path, ws: &str, body: &str, pace: &impl Pace) -> bool {
    if ob_proc::under_agent() {
        return push(meta, ws, Notice::Message(Sender::Agent), body, pace);
    }
    store::push_typed(meta, ws, body, pace)
        .is_some_and(|id| ask(meta, ws, (Notice::Message(Sender::You), body), id, pace))
}

/// Who this process sends as.
#[must_use]
pub fn caller() -> Sender {
    let tab = std::env::var("OVERBRIDGE_TAB").ok();

    Sender::of_caller(ob_proc::under_agent(), tab.as_deref())
}

/// Open the task a stored notice asks for; always true.
fn ask(
    meta: &Path,
    ws: &str,
    (notice, body): (Notice, &str),
    id: String,
    pace: &impl Pace,
) -> bool {
    let (title, automated) = match notice {
        Notice::Message(sender) => (format!("answer: {}", title_of(body)), sender != Sender::You),
        Notice::Proposal => (format!("change your proposal: {}", title_of(body)), false),
        Notice::Task | Notice::Conflict | Notice::Ci | Notice::Info => return true,
    };
    let asked = Raise {
        source: id,
        kind: TaskKind::Ack,
        title,
        automated,
    };

    // the message is stored: a task failure must not make the sender repeat it
    drop(raise(meta, ws, &[asked], pace));

    true
}

/// No-op if the inbox holds the id, else opens the category's task first. A task failure does not stop the delivery.
#[must_use]
pub fn push_once(meta: &Path, ws: &str, once: &Once<'_>, pace: &impl Pace) -> bool {
    if !inbox::holds(meta, ws, once.id)
        && let Some(kind) = kind_of(once.category)
    {
        let asked = Raise {
            source: once.id.to_owned(),
            kind,
            title: once.summary.to_owned(),
            automated: once.sender != Sender::You.key(),
        };
        drop(raise(meta, ws, &[asked], pace));
    }

    inbox::push_once(meta, ws, once, pace)
}
