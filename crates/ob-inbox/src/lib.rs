//! What reaches a workspace's inbox and the task each event opens.
//!
//! The event goes to `ob_fs::inbox`; the task goes to the workspace's `state.json` record. The two locks are never held
//! together.

use std::io::ErrorKind;
use std::path::Path;
use std::time::SystemTime;

use ob_fs::inbox::{self, Notice, Once};
use ob_fs::{LockPolicy, Pace, UpdateError, update_json_then};
use ob_gh::iso_text;
use ob_history::store::file_for;
use ob_proto::Extra;
use ob_proto::gui::TaskCounts;
use ob_proto::history::{HistoryRecord, TasksRecord};
use ob_proto::state::{Task, TaskKind};
use ob_task::New;
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

/// A title is one line of at most this many characters.
const TITLE_MAX: usize = 80;

/// One task an event asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Raise {
    /// Events with the same source share one task.
    pub source: String,
    pub kind: TaskKind,
    pub title: String,
}

/// The task kind an event of `category` opens; none for one that asks for no action.
#[must_use]
pub fn kind_of(category: &str) -> Option<TaskKind> {
    match category {
        "conflict" => Some(TaskKind::Conflict),
        "ci-failure" => Some(TaskKind::Ci),
        "review-feedback" | "message" => Some(TaskKind::Ack),
        "next-stack" => Some(TaskKind::Impl),
        _ => None,
    }
}

/// Why a task list was not read or written.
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

/// The task list of a workspace record.
///
/// # Errors
/// The list is not of the shape this build reads.
pub fn tasks_of(record: &Value) -> Result<Vec<Task>, TaskError> {
    record.get("tasks").map_or_else(
        || Ok(Vec::new()),
        |tasks| serde_json::from_value(tasks.clone()).map_err(TaskError::BadTasks),
    )
}

/// Keep the new counts in the history of `ws`. The change is already made, so a failed append is dropped. A plain append:
/// cutting a full file here could drop a line another writer adds at the same time.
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

/// One locked read, change and write of the task list of `ws`; a refusal writes nothing. Counts that moved are recorded
/// under the same lock as of `at`, so history keeps the order of the changes.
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

/// Whether `ws` has a record to hold tasks; an orchestration tab has an inbox and none.
fn has_record(meta: &Path, ws: &str) -> Result<bool, TaskError> {
    let text = match std::fs::read_to_string(meta.join("state.json")) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(TaskError::State(err.to_string())),
    };
    let state: Value =
        serde_json::from_str(&text).map_err(|err| TaskError::State(err.to_string()))?;

    Ok(state
        .get("workspaces")
        .and_then(|all| all.get(ws))
        .is_some())
}

fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("an inbox event");

    line.chars().take(TITLE_MAX).collect()
}

/// Open or reopen the tasks `asked` of `ws`.
///
/// # Errors
/// The state file was not read or not written.
pub fn raise(meta: &Path, ws: &str, asked: &[Raise], pace: &impl Pace) -> Result<(), TaskError> {
    if asked.is_empty() || !has_record(meta, ws)? {
        return Ok(());
    }
    let ms = pace
        .now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or(0);
    let now = iso_text(ms);

    change_tasks(meta, ws, pace, ms, |tasks| {
        for one in asked {
            let title = title_of(&one.title);
            let new = New {
                title: &title,
                kind: one.kind.clone(),
                after: &[],
            };
            ob_task::raise(tasks, &one.source, &new, &now).map_err(|why| why.to_string())?;
        }

        Ok(())
    })
}

/// Put a notice in the inbox of `ws` and open the task it asks for. A watch task opens none here: its causes do.
#[must_use]
pub fn push(meta: &Path, ws: &str, notice: Notice, body: &str, pace: &impl Pace) -> bool {
    inbox::push(meta, ws, notice, body, pace)
        .is_some_and(|id| ask(meta, ws, (notice, body), id, pace))
}

/// [`push`] for the message a person typed or pressed in a frontend, signing a ship request (`ob_fs::inbox::push_typed`).
/// A frontend an agent runs signs nothing: its key presses are the agent's.
#[must_use]
pub fn push_typed(meta: &Path, ws: &str, body: &str, pace: &impl Pace) -> bool {
    if ob_proc::under_agent() {
        return push(meta, ws, Notice::Message, body, pace);
    }
    inbox::push_typed(meta, ws, body, pace)
        .is_some_and(|id| ask(meta, ws, (Notice::Message, body), id, pace))
}

/// Open the task a stored notice asks for; always true.
fn ask(
    meta: &Path,
    ws: &str,
    (notice, body): (Notice, &str),
    id: String,
    pace: &impl Pace,
) -> bool {
    let title = match notice {
        Notice::Message => format!("answer: {}", title_of(body)),
        Notice::Proposal => format!("change your proposal: {}", title_of(body)),
        Notice::Task | Notice::Conflict | Notice::Ci | Notice::Info => return true,
    };
    let asked = Raise {
        source: id,
        kind: TaskKind::Ack,
        title,
    };

    // the message is stored: a task failure must not make the sender repeat it
    drop(raise(meta, ws, &[asked], pace));

    true
}

/// Add `once` unless the inbox holds its id, opening the task of its category first. A task failure does not stop
/// the delivery.
#[must_use]
pub fn push_once(meta: &Path, ws: &str, once: &Once<'_>, pace: &impl Pace) -> bool {
    if !inbox::holds(meta, ws, once.id)
        && let Some(kind) = kind_of(once.category)
    {
        let asked = Raise {
            source: once.id.to_owned(),
            kind,
            title: once.summary.to_owned(),
        };
        drop(raise(meta, ws, &[asked], pace));
    }

    inbox::push_once(meta, ws, once, pace)
}
