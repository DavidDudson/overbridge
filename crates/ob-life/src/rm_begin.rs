//! Removal without making the user wait: refuse on unsaved work, mark removing, start the detached worker
//! (`rm <ws> --background-finish`).

use std::fs::File;
use std::os::unix::process::CommandExt as _;
use std::process::{Command, Stdio};

use ob_cli::Env;
use ob_git::Git;
use ob_proc::tree::is_orchestration_tab;
use serde_json::{Value, json};

use crate::order::is_removing;
use crate::rm::{claims_of, limits, listed_workspaces};
use crate::rm_cache::top_record;
use crate::rm_finish::KILL;
use crate::rm_types::{RemoveError, failed, orchestration_refusal};
use crate::rm_unsaved::{Site, no_unsaved_work};
use crate::state::update_state;

/// The cause a removal is credited to when the caller names none: the Cleanup button.
const DEFAULT_CAUSE: &str = "cleanup";

/// Who asks.
#[derive(Debug, Clone, Copy)]
pub struct Begin<'begin> {
    /// Cleanup log credit: `cleanup` (default), `merged`, `session-ended`, `kill`, `watching` or `paused`.
    /// `kill` skips every unsaved-work check and discards that work.
    pub cause: Option<&'begin str>,
}

/// Why the removal worker could not be started.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct SpawnError(pub String);

impl SpawnError {
    fn of(fault: impl std::fmt::Display) -> Self {
        Self(fault.to_string())
    }
}

/// What `begin_removal` drives.
pub struct BeginIo<'io> {
    /// The clock, in ms since the epoch.
    pub now_ms: u64,
    /// Starts the detached worker for a workspace and returns its pid; see [`worker_spawner`].
    pub spawn: &'io dyn Fn(&str) -> Result<u32, SpawnError>,
    pub top: &'io dyn Fn(&str) -> Option<Value>,
}

impl std::fmt::Debug for BeginIo<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("BeginIo")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// A spawner of the removal worker: `own rm <ws> --background-finish` from the workspaces root, in its own
/// process group so it outlives the caller, stdout and stderr in `<meta>/remove/<ws>.log`.
///
/// `own` is this CLI's program and leading arguments.
pub fn worker_spawner(
    env: &Env,
    own: Vec<String>,
) -> impl Fn(&str) -> Result<u32, SpawnError> + use<> {
    let (root, meta) = (env.root.clone(), env.meta());

    move |ws| {
        let (program, lead) = own
            .split_first()
            .ok_or_else(|| SpawnError::of("no command to run the worker with"))?;
        let folder = meta.join("remove");

        std::fs::create_dir_all(&folder).map_err(SpawnError::of)?;
        let log = File::create(folder.join(format!("{ws}.log"))).map_err(SpawnError::of)?;
        let again = log.try_clone().map_err(SpawnError::of)?;
        let mut child = Command::new(program)
            .args(lead)
            .args(["rm", ws, "--background-finish"])
            .current_dir(&root)
            .stdin(Stdio::null())
            .stdout(log)
            .stderr(again)
            .process_group(0)
            .spawn()
            .map_err(|fault| SpawnError(format!("could not start the removal worker: {fault}")))?;
        let pid = child.id();

        // reap it when it ends, so a long-lived caller (a sidebar) leaves no zombie; the worker itself outlives a short-lived one
        std::thread::spawn(move || drop(child.wait()));

        Ok(pid)
    }
}

/// Mark `ws` removing under the state lock; false when another sidebar got there first.
fn claim(env: &Env, ws: &str, cause: &str, io: &BeginIo<'_>) -> Result<bool, RemoveError> {
    update_state(&env.meta(), |state| {
        let Some(record) = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .and_then(|all| all.get_mut(ws))
            .and_then(Value::as_object_mut)
        else {
            return Ok(false);
        };

        if is_removing(record, io.now_ms) {
            return Ok(false);
        }
        // the mark is consumed: the removal it announced has begun
        record.shift_remove("markedForRemoval");
        record.shift_remove("removeError");
        record.shift_remove("removeErrorAt");
        record.shift_remove("removing");
        record.insert(
            "removing".to_owned(),
            json!({"since": ob_time::iso_text(io.now_ms), "cause": cause}),
        );

        Ok(true)
    })
    .map_err(|_unreadable| failed("state.json cannot be read or written. Nothing was changed"))
}

/// Set `ws`'s removal mark to carry the worker's `pid`, or take the mark off when there is no worker (`pid` is none).
fn record_worker(env: &Env, ws: &str, pid: Option<u32>) -> Result<(), RemoveError> {
    update_state(&env.meta(), |state| {
        let found = state
            .get_mut("workspaces")
            .and_then(Value::as_object_mut)
            .and_then(|all| all.get_mut(ws))
            .and_then(Value::as_object_mut);

        if let Some(record) = found {
            match (
                pid,
                record.get_mut("removing").and_then(Value::as_object_mut),
            ) {
                (Some(worker), Some(mark)) => {
                    mark.insert("pid".to_owned(), Value::from(worker));
                }
                (None, _mark) => {
                    record.shift_remove("removing");
                }
                (Some(_), None) => {}
            }
        }

        Ok(())
    })
    .map_err(|_unreadable| failed("state.json cannot be read or written"))
}

/// Remove `ws` without making the user wait: refuse on unsaved work (`kill` does not look), else mark it
/// removing (sidebars hide it) and start the worker.
///
/// The outcome goes in the cleanup log, the worker's output in `<meta>/remove/<ws>.log`.
///
/// # Errors
/// [`RemoveError::Failed`] with the worded refusal (orchestration tab, removal under way, unsaved work, unknown
/// workspace), or when the worker cannot start (`ws` is then not marked removing).
pub fn begin_removal(
    env: &Env,
    ws: &str,
    begin: &Begin<'_>,
    io: &BeginIo<'_>,
) -> Result<(), RemoveError> {
    if is_orchestration_tab(ws) {
        return Err(failed(orchestration_refusal(ws)));
    }
    let cause = begin.cause.unwrap_or(DEFAULT_CAUSE);
    // a config the worker would refuse is refused here, while nothing is marked removing
    limits(&env.root)?;
    let listed = listed_workspaces(env)?;
    let record = listed
        .get(ws)
        .and_then(Value::as_object)
        .ok_or_else(|| failed(format!("no workspace '{ws}'")))?;
    let already = || failed(format!("{ws} is already being removed"));

    if is_removing(record, io.now_ms) {
        return Err(already());
    }

    if cause != KILL {
        let claims = claims_of(ws, record)?;
        let site = Site {
            env,
            ws,
            claims: &claims,
        };

        if !no_unsaved_work(&site, &Git::default(), top_record((io.top)(ws)).as_ref()) {
            return Err(failed(format!(
                "{ws} has uncommitted changes or unpushed commits. Not removing"
            )));
        }
    }
    // several sidebars can start the same automatic removal at once, so the check and the mark share one lock
    if !claim(env, ws, cause, io)? {
        return Err(already());
    }
    let pid = match (io.spawn)(ws) {
        Ok(pid) => pid,
        Err(why) => {
            // the spawn error is what the caller needs; a mark that stays is cleared by the removal grace period
            drop(record_worker(env, ws, None));

            return Err(failed(why.0));
        }
    };

    record_worker(env, ws, Some(pid))
}
