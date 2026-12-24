//! The rules of a workspace's task list. Pure: the caller stores the list and passes the time in.

use ob_proto::Extra;
use ob_proto::gui::{TaskAcs, TaskCounts, TaskLeft, TaskNoted, TaskStatus};
use ob_proto::state::{Resolution, Task, TaskKind, TaskResult};
use serde::Deserialize as _;
use serde_json::Value;

#[cfg(test)]
mod tests;

/// Why a change was refused; the list is left as it was.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("no task {0}")]
    Unknown(u64),
    #[error("a task needs a title")]
    NoTitle,
    #[error("task {0} cannot depend on itself")]
    OnItself(u64),
    #[error("task {on} already depends on task {id}")]
    Cycle { id: u64, on: u64 },
    #[error("task {id} waits on {}", list(.on))]
    Waiting { id: u64, on: Vec<u64> },
    #[error("resolving as {0} needs a note")]
    NoNote(String),
}

fn list(ids: &[u64]) -> String {
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();

    format!("task {}", ids.join(", "))
}

/// A task to add.
#[derive(Debug, Clone)]
pub struct New<'a> {
    pub title: &'a str,
    pub kind: TaskKind,
    pub after: &'a [u64],
}

fn find(tasks: &[Task], id: u64) -> Result<&Task, Refusal> {
    tasks
        .iter()
        .find(|task| task.id == id)
        .ok_or(Refusal::Unknown(id))
}

fn find_mut(tasks: &mut [Task], id: u64) -> Result<&mut Task, Refusal> {
    tasks
        .iter_mut()
        .find(|task| task.id == id)
        .ok_or(Refusal::Unknown(id))
}

fn result_of(task: &Task) -> Option<&TaskResult> {
    task.resolution
        .as_ref()
        .map(|resolution| &resolution.result)
}

/// Whether the task lets the ones after it start.
fn met(task: &Task) -> bool {
    matches!(
        result_of(task),
        Some(TaskResult::Done | TaskResult::Obsolete | TaskResult::Skipped)
    )
}

fn waiting_on(tasks: &[Task], task: &Task) -> Vec<u64> {
    task.after
        .iter()
        .copied()
        .filter(|&on| !find(tasks, on).is_ok_and(met))
        .collect()
}

/// Whether `from` depends on `target`, directly or through others.
fn reaches(tasks: &[Task], from: u64, target: u64) -> bool {
    let mut seen = Vec::new();
    let mut queue = vec![from];

    while let Some(id) = queue.pop() {
        if id == target {
            return true;
        }
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        if let Ok(task) = find(tasks, id) {
            queue.extend_from_slice(&task.after);
        }
    }

    false
}

/// Append a task and answer its id.
///
/// # Errors
/// An empty title, or a dependency that is not in the list.
pub fn add(tasks: &mut Vec<Task>, new: &New<'_>, now: &str) -> Result<u64, Refusal> {
    let title = new.title.replace(char::is_control, " ");
    let title = title.trim();

    if title.is_empty() {
        return Err(Refusal::NoTitle);
    }
    let mut after = Vec::new();

    for &on in new.after {
        find(tasks, on)?;
        if !after.contains(&on) {
            after.push(on);
        }
    }
    let id = tasks
        .iter()
        .map(|task| task.id)
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    tasks.push(Task {
        id,
        title: title.to_owned(),
        kind: new.kind.clone(),
        after,
        created: now.to_owned(),
        started_at: None,
        resolution: None,
        source: None,
        extra: Extra::new(),
    });

    Ok(id)
}

/// The task `source` asks for: added when there is none, reopened when it was resolved, left alone while it is open.
///
/// # Errors
/// An empty title.
pub fn raise(
    tasks: &mut Vec<Task>,
    source: &str,
    new: &New<'_>,
    now: &str,
) -> Result<u64, Refusal> {
    if let Some(task) = tasks
        .iter_mut()
        .find(|task| task.source.as_deref() == Some(source))
    {
        // blocked, skipped and the rest stay as the agent left them, note included
        if task
            .resolution
            .take_if(|resolution| resolution.result == TaskResult::Done)
            .is_some()
        {
            task.started_at = None;
        }

        return Ok(task.id);
    }
    let id = add(tasks, new, now)?;
    find_mut(tasks, id)?.source = Some(source.to_owned());

    Ok(id)
}

/// Make task `id` wait on task `on`.
///
/// # Errors
/// An unknown id, or a dependency that would close a cycle.
pub fn dep(tasks: &mut [Task], id: u64, on: u64) -> Result<(), Refusal> {
    find(tasks, id)?;
    find(tasks, on)?;

    if id == on {
        return Err(Refusal::OnItself(id));
    }
    if reaches(tasks, on, id) {
        return Err(Refusal::Cycle { id, on });
    }
    let task = find_mut(tasks, id)?;

    if !task.after.contains(&on) {
        task.after.push(on);
    }

    Ok(())
}

/// Start task `id`, reopening it when it was resolved.
///
/// # Errors
/// An unknown id, or a dependency not yet met.
pub fn start(tasks: &mut [Task], id: u64, now: &str) -> Result<(), Refusal> {
    let on = waiting_on(tasks, find(tasks, id)?);

    if !on.is_empty() {
        return Err(Refusal::Waiting { id, on });
    }
    let task = find_mut(tasks, id)?;
    task.started_at = Some(now.to_owned());
    task.resolution = None;

    Ok(())
}

/// End task `id`.
///
/// # Errors
/// An unknown id, no note for anything but `done`, or `done` while a dependency is not yet met.
pub fn resolve(
    tasks: &mut [Task],
    id: u64,
    result: TaskResult,
    note: Option<&str>,
    now: &str,
) -> Result<(), Refusal> {
    let on = waiting_on(tasks, find(tasks, id)?);
    let note = note.map(str::trim).filter(|note| !note.is_empty());

    if note.is_none() && result != TaskResult::Done {
        return Err(Refusal::NoNote(result.as_str().to_owned()));
    }
    if result == TaskResult::Done && !on.is_empty() {
        return Err(Refusal::Waiting { id, on });
    }
    let task = find_mut(tasks, id)?;
    task.resolution = Some(Resolution {
        result,
        note: note.map(str::to_owned),
        at: now.to_owned(),
        extra: Extra::new(),
    });

    Ok(())
}

fn noted(task: &Task) -> TaskNoted {
    TaskNoted {
        id: task.id,
        title: task.title.clone(),
        kind: task.kind.clone(),
        note: task
            .resolution
            .as_ref()
            .and_then(|resolution| resolution.note.clone()),
    }
}

/// Whether an unmet dependency of `task`, direct or through other unmet ones, is blocked.
fn held_back(tasks: &[Task], task: &Task) -> bool {
    let mut seen = Vec::new();
    let mut queue = waiting_on(tasks, task);

    while let Some(id) = queue.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        if let Ok(task) = find(tasks, id) {
            if result_of(task) == Some(&TaskResult::Blocked) {
                return true;
            }
            queue.extend(waiting_on(tasks, task));
        }
    }

    false
}

/// The tasks still to work on: unresolved or failed, and not behind a blocked one.
#[must_use]
pub fn open(tasks: &[Task]) -> Vec<&Task> {
    tasks
        .iter()
        .filter(|task| matches!(result_of(task), None | Some(TaskResult::Failed)))
        .filter(|task| !held_back(tasks, task))
        .collect()
}

/// What `ws` still has to do.
#[must_use]
pub fn status(ws: &str, tasks: &[Task]) -> TaskStatus {
    let mut left = Vec::new();
    let mut blocked = Vec::new();
    let mut acs = TaskAcs::default();

    for task in tasks {
        if task.kind == TaskKind::Ac {
            match result_of(task) {
                Some(TaskResult::Done) => acs.met.push(noted(task)),
                Some(TaskResult::Skipped | TaskResult::Obsolete) => acs.skipped.push(noted(task)),
                _ => acs.open.push(noted(task)),
            }
        } else if result_of(task) == Some(&TaskResult::Blocked) {
            blocked.push(noted(task));
        } else if !met(task) {
            left.push(TaskLeft {
                id: task.id,
                title: task.title.clone(),
                kind: task.kind.clone(),
                started: task.started_at.is_some(),
                failed: result_of(task) == Some(&TaskResult::Failed),
                waiting_on: waiting_on(tasks, task),
            });
        }
    }

    TaskStatus {
        ws: ws.to_owned(),
        left,
        blocked,
        acs,
    }
}

/// The counts of a status.
#[must_use]
pub fn counts(status: &TaskStatus) -> TaskCounts {
    let count = |len: usize| u64::try_from(len).unwrap_or(u64::MAX);

    TaskCounts {
        left: count(status.left.len()),
        blocked: count(status.blocked.len()),
        acs_met: count(status.acs.met.len()),
        acs_skipped: count(status.acs.skipped.len()),
        acs_open: count(status.acs.open.len()),
    }
}

/// The counts of the task rows of a state record; none with no readable task. A row that does not read is left out.
#[must_use]
pub fn counts_of(rows: &[Value]) -> Option<TaskCounts> {
    let tasks: Vec<Task> = rows
        .iter()
        .filter_map(|row| Task::deserialize(row).ok())
        .collect();

    (!tasks.is_empty()).then(|| counts(&status("", &tasks)))
}

/// `3 left · 1 blocked · AC 2/5`, without the zero parts; empty when nothing is left to say. A skipped AC is out of the total.
#[must_use]
pub fn counts_text(counts: &TaskCounts) -> String {
    let acs = counts.acs_met.saturating_add(counts.acs_open);
    let parts = [
        (counts.left > 0).then(|| format!("{} left", counts.left)),
        (counts.blocked > 0).then(|| format!("{} blocked", counts.blocked)),
        (acs > 0).then(|| format!("AC {}/{acs}", counts.acs_met)),
    ];

    parts.into_iter().flatten().collect::<Vec<_>>().join(" · ")
}
