//! Pure: the caller stores the list and passes the time in.

use ob_proto::Extra;
use ob_proto::gui::{TaskAcs, TaskCounts, TaskLeft, TaskNoted, TaskRow, TaskStatus};
use ob_proto::state::{CommentOutcome, Resolution, Task, TaskComment, TaskKind, TaskResult};
use serde::Deserialize as _;
use serde_json::Value;

#[cfg(test)]
mod tests;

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
    #[error("task {id} has {count} comment(s) without an outcome")]
    Untriaged { id: u64, count: usize },
    #[error("task {0} fixes a review comment: pass --commit <sha>")]
    NoCommit(u64),
    #[error("'{0}' is not a commit id (7 to 40 hex digits)")]
    BadCommit(String),
    #[error("--commit is only for finishing a task that fixes a review comment, not task {0}")]
    StrayCommit(u64),
    #[error("task {id} holds no comment '{comment}'")]
    NoComment { id: u64, comment: String },
    #[error("comment '{comment}' already has fix task {task}")]
    HasFix { comment: String, task: u64 },
    #[error("declining a comment needs a reason (--note)")]
    NoReason,
}

/// What triage says of one comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict<'a> {
    /// Open a fix task, titled after the comment when `None`.
    Fix(Option<&'a str>),
    Decline(&'a str),
}

fn list(ids: &[u64]) -> String {
    let ids: Vec<String> = ids.iter().map(u64::to_string).collect();

    format!("task {}", ids.join(", "))
}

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

/// # Errors
/// An empty title, or an unknown dependency.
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
        automated: false,
        comments: Vec::new(),
        extra: Extra::new(),
    });

    Ok(id)
}

/// Says whether an inbox message the person did not send opened task `id`.
///
/// # Errors
/// There is no such task.
pub fn set_automated(tasks: &mut [Task], id: u64, automated: bool) -> Result<(), Refusal> {
    find_mut(tasks, id)?.automated = automated;

    Ok(())
}

/// The task `source` asks for: added when new, reopened when resolved, left alone while open.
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

/// A comment kept from a removed list, cut loose from that list's task ids: a pending fix is to be triaged again.
fn detached(comment: &TaskComment) -> TaskComment {
    let outcome = match &comment.outcome {
        Some(CommentOutcome::Fix { .. }) | None => None,
        Some(CommentOutcome::Met { commit, .. }) => Some(CommentOutcome::Met {
            task: 0,
            commit: commit.clone(),
        }),
        declined @ Some(CommentOutcome::Declined { .. }) => declined.clone(),
    };

    TaskComment {
        outcome,
        ..comment.clone()
    }
}

/// The triage task of `source`, holding `comments`: added when missing, reopened when one of them is new.
///
/// # Errors
/// An empty title.
pub fn file_comments(
    tasks: &mut Vec<Task>,
    source: &str,
    title: &str,
    comments: &[TaskComment],
    now: &str,
) -> Result<u64, Refusal> {
    let held = tasks
        .iter()
        .find(|task| task.source.as_deref() == Some(source))
        .map(|task| task.id);
    let id = match held {
        Some(id) => id,
        None => raise(
            tasks,
            source,
            &New {
                title,
                kind: TaskKind::Ack,
                after: &[],
            },
            now,
        )?,
    };
    let task = find_mut(tasks, id)?;
    let fresh: Vec<TaskComment> = comments
        .iter()
        .filter(|new| task.comments.iter().all(|old| old.id != new.id))
        .map(detached)
        .collect();

    if !fresh.is_empty() {
        task.comments.extend(fresh);
        task.started_at = None;
        // a list rebuilt after its workspace was removed owes nothing already answered
        let answered = held.is_none() && task.comments.iter().all(|one| one.outcome.is_some());
        task.resolution = answered.then(|| Resolution {
            result: TaskResult::Done,
            note: None,
            at: now.to_owned(),
            extra: Extra::new(),
        });
    }

    Ok(id)
}

/// Records the outcome of one comment of triage task `id`; answers the fix task it added.
///
/// # Errors
/// An unknown task or comment, a decline with no reason, or a comment already fixed or being fixed.
pub fn triage(
    tasks: &mut Vec<Task>,
    id: u64,
    comment: &str,
    verdict: Verdict<'_>,
    now: &str,
) -> Result<Option<u64>, Refusal> {
    let missing = || Refusal::NoComment {
        id,
        comment: comment.to_owned(),
    };
    let held = find(tasks, id)?
        .comments
        .iter()
        .find(|held| held.id == comment)
        .ok_or_else(missing)?;

    if let Some(CommentOutcome::Fix { task } | CommentOutcome::Met { task, .. }) = held.outcome {
        return Err(Refusal::HasFix {
            comment: comment.to_owned(),
            task,
        });
    }
    let (outcome, added) = match verdict {
        Verdict::Decline(reason) => {
            let reason = reason.replace(char::is_control, " ");
            let reason = reason.trim();

            if reason.is_empty() {
                return Err(Refusal::NoReason);
            }
            let declined = CommentOutcome::Declined {
                reason: reason.to_owned(),
            };

            (declined, None)
        }
        Verdict::Fix(title) => {
            let title = title.map_or_else(|| format!("fix: {}", held.label), str::to_owned);
            let fix = add(
                tasks,
                &New {
                    title: &title,
                    kind: TaskKind::Impl,
                    after: &[],
                },
                now,
            )?;
            find_mut(tasks, fix)?.source = Some(format!("fix:{comment}"));

            (CommentOutcome::Fix { task: fix }, Some(fix))
        }
    };

    if let Some(held) = find_mut(tasks, id)?
        .comments
        .iter_mut()
        .find(|held| held.id == comment)
    {
        held.outcome = Some(outcome);
    }

    Ok(added)
}

/// The outcome of the comment that task `id` fixes.
fn fixed_by(tasks: &mut [Task], id: u64) -> Option<&mut CommentOutcome> {
    tasks
        .iter_mut()
        .flat_map(|task| &mut task.comments)
        .filter_map(|comment| comment.outcome.as_mut())
        .find(|outcome| {
            matches!(outcome, CommentOutcome::Fix { task } | CommentOutcome::Met { task, .. } if *task == id)
        })
}

fn is_commit(text: &str) -> bool {
    (7..=40).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// # Errors
/// An unknown id, or a dependency cycle.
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

/// Reopens a resolved task.
///
/// # Errors
/// An unknown id, or an unmet dependency.
pub fn start(tasks: &mut [Task], id: u64, now: &str) -> Result<(), Refusal> {
    let on = waiting_on(tasks, find(tasks, id)?);

    if !on.is_empty() {
        return Err(Refusal::Waiting { id, on });
    }
    let task = find_mut(tasks, id)?;
    task.started_at = Some(now.to_owned());
    task.resolution = None;

    if let Some(outcome) = fixed_by(tasks, id)
        && matches!(outcome, CommentOutcome::Met { .. })
    {
        *outcome = CommentOutcome::Fix { task: id };
    }

    Ok(())
}

/// `done` on a task that fixes a review comment marks the comment met in `commit`; giving the task up declines the
/// comment for the note's reason, and any other result leaves it to be fixed.
///
/// # Errors
/// An unknown id, no note for anything but `done`, `done` with an unmet dependency or an untriaged comment, or a
/// `commit` that is missing, malformed or not asked for.
pub fn resolve(
    tasks: &mut [Task],
    id: u64,
    result: TaskResult,
    (note, commit): (Option<&str>, Option<&str>),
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
    if result == TaskResult::Done {
        let count = find(tasks, id)?
            .comments
            .iter()
            .filter(|comment| comment.outcome.is_none())
            .count();

        if count > 0 {
            return Err(Refusal::Untriaged { id, count });
        }
    }
    let fixes = result == TaskResult::Done && fixed_by(tasks, id).is_some();

    match commit {
        None if fixes => return Err(Refusal::NoCommit(id)),
        Some(_) if !fixes => return Err(Refusal::StrayCommit(id)),
        Some(commit) if !is_commit(commit) => return Err(Refusal::BadCommit(commit.to_owned())),
        _ => {}
    }
    let outcome = match (&result, commit) {
        (TaskResult::Done, Some(commit)) => CommentOutcome::Met {
            task: id,
            commit: commit.to_owned(),
        },
        (TaskResult::Skipped | TaskResult::Obsolete, _) => CommentOutcome::Declined {
            reason: note.unwrap_or_default().replace(char::is_control, " "),
        },
        _ => CommentOutcome::Fix { task: id },
    };
    let task = find_mut(tasks, id)?;
    task.resolution = Some(Resolution {
        result,
        note: note.map(str::to_owned),
        at: now.to_owned(),
        extra: Extra::new(),
    });

    if let Some(held) = fixed_by(tasks, id) {
        *held = outcome;
    }

    Ok(())
}

fn noted(task: &Task) -> TaskNoted {
    TaskNoted {
        id: task.id,
        title: task.title.clone(),
        kind: (&task.kind).into(),
        note: task
            .resolution
            .as_ref()
            .and_then(|resolution| resolution.note.clone()),
    }
}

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

/// Unresolved or failed, and not behind a blocked one, directly or through unmet ones.
#[must_use]
pub fn open(tasks: &[Task]) -> Vec<&Task> {
    tasks
        .iter()
        .filter(|task| matches!(result_of(task), None | Some(TaskResult::Failed)))
        .filter(|task| !held_back(tasks, task))
        .collect()
}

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
                kind: (&task.kind).into(),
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
        all: Vec::new(),
    }
}

/// Every task in list order, finished ones included.
#[must_use]
pub fn rows(tasks: &[Task]) -> Vec<TaskRow> {
    tasks.iter().map(Into::into).collect()
}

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

/// Unreadable rows are left out; None when none reads.
#[must_use]
pub fn counts_of(rows: &[Value]) -> Option<TaskCounts> {
    let tasks: Vec<Task> = rows
        .iter()
        .filter_map(|row| Task::deserialize(row).ok())
        .collect();

    (!tasks.is_empty()).then(|| counts(&status("", &tasks)))
}

/// Tasks resolved `done`, acceptance criteria aside; None when no row reads.
#[must_use]
pub fn done_of(rows: &[Value]) -> Option<u64> {
    let mut tasks = rows
        .iter()
        .filter_map(|row| Task::deserialize(row).ok())
        .peekable();
    tasks.peek()?;
    let done = tasks
        .filter(|task| task.kind != TaskKind::Ac && result_of(task) == Some(&TaskResult::Done))
        .count();

    Some(u64::try_from(done).unwrap_or(u64::MAX))
}

/// `3 left · 1 blocked · AC 2/5` without the zero parts, empty when all are zero. A skipped AC is out of the total.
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
