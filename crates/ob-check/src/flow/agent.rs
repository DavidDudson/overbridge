//! An agent's check: it waits less than a person's, leaves a detached holder to run when its turn comes and is woken with the result.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_checkq::hold::{
    AGENT_JOIN_SECONDS, HOLD_ENV, Launch as HolderLaunch, Stamped, Who, detached_message,
    holder_argv, holder_for,
};
use ob_checkq::ticket::{Hold, Ticket, read_tickets};
use ob_checkq::wake::{self, Check, Outcome, Settled};
use ob_checkq::watch::agent_wait_seconds;
use ob_config::load_root_layers;
use ob_env::Env;
use ob_fs::Pace as _;

use super::settle::{Stored, stored_failure};
use super::{Io, Parsed, Plan, SystemHost, queue, system_clock_ms};
use crate::queue::Host as _;

/// How many of a failure's last lines a wake keeps.
pub(super) const WAKE_TAIL_LINES: usize = 40;
/// The watch ticks this often.
const WATCH_TICK_MS: i64 = 60_000;
/// How long a detached holder waits for its turn: it blocks no call and its agent ended the turn on it, so `wait-seconds` does not apply.
const HOLDER_WAIT_SECONDS: u64 = 6 * 60 * 60;
/// The Bash call's limit when the agent was launched without one.
const UNSET_CALL_SECONDS: u64 = 600;
/// The least queue wait plus the margin a Bash call keeps on top of a time limit.
const CALL_OVERHEAD_SECONDS: u64 = 60;
/// How often a joining call looks for the holder to end.
const JOIN_POLL_MS: u64 = 1_000;

/// Where a check's wake and holder are kept: the meta folder, the plan, and the repo-relative folder it runs from.
#[derive(Clone, Copy)]
pub(super) struct Site<'a> {
    pub(super) meta: &'a Path,
    pub(super) plan: &'a Plan,
    pub(super) pass_dir: &'a str,
}

/// One check of a `--changed` run: the batch its wake joins, whether an earlier step already left the turn, and whether this one was woken.
#[derive(Debug)]
pub(crate) struct WakeRun {
    pub(crate) batch: String,
    pub(crate) detach_now: bool,
    pub(crate) queued: Cell<bool>,
}

/// What an agent's run may do besides queue.
#[derive(Debug)]
pub(super) struct Agent<'a> {
    pub(super) asked: bool,
    /// Set in a detached holder.
    pub(super) hold: Option<Stamped>,
    /// `check-wake.agent-wait-seconds`, when the run may end the agent's turn and be woken.
    pub(super) wake_wait: Option<u64>,
    pub(super) batch: String,
    pub(super) hold_stamp: Option<String>,
    /// How long the agent's Bash call may run, when its launch said.
    call_seconds: Option<u64>,
    run: Option<&'a WakeRun>,
}

fn misfit(timeout_seconds: u64, call_seconds: u64) -> Option<String> {
    (timeout_seconds.saturating_add(CALL_OVERHEAD_SECONDS) > call_seconds).then(|| {
        format!(
            "the {timeout_seconds}s time limit does not fit this agent's {call_seconds}s Bash call. The limit changed after the agent started: restart it (or pass a lower --timeout-seconds)"
        )
    })
}

fn text(vars: &dyn Fn(&str) -> Option<String>, key: &str) -> Option<String> {
    vars(key).filter(|value| !value.is_empty())
}

/// `current` reads the stamp of the worktree now.
pub(super) fn plan_of<'a>(
    env: &Env,
    io: Io<'a>,
    stamp: Option<&str>,
    current: &dyn Fn() -> Option<String>,
) -> Agent<'a> {
    let Io {
        vars,
        stdout_file,
        wake: run,
        ..
    } = io;
    let to_file = stdout_file.is_some();
    let asked = text(vars, "CLAUDECODE").is_some();
    let hold = ob_checkq::hold::parse(text(vars, HOLD_ENV).as_deref());
    let wake_wait = (asked && hold.is_none() && (!to_file || run.is_some()))
        .then(|| load_root_layers(&env.root.join("config.yml"), env.vocabulary).ok())
        .flatten()
        .and_then(|layers| {
            let json = layers.to_json();

            (json
                .pointer("/checkWake/enabled")
                .and_then(serde_json::Value::as_bool)
                == Some(true))
            .then(|| {
                json.pointer("/checkWake/agentWaitSeconds")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(30)
            })
        });
    let hold_stamp = stamp
        .map(str::to_owned)
        .or_else(|| wake_wait.and_then(|_| current()));

    let call_seconds = text(vars, "BASH_DEFAULT_TIMEOUT_MS")
        .and_then(|ms| ms.parse::<u64>().ok())
        .map(|ms| ms / 1_000);

    Agent {
        call_seconds,
        asked,
        hold,
        wake_wait,
        batch: run.map_or_else(
            || format!("{}-{}", system_clock_ms(), std::process::id()),
            |found| found.batch.clone(),
        ),
        hold_stamp,
        run,
    }
}

impl Agent<'_> {
    /// The wait before an agent's run gives up.
    pub(super) fn wait_seconds(&self, plan: &Plan) -> u64 {
        if self.hold.is_some() {
            return plan.wait_seconds.max(HOLDER_WAIT_SECONDS);
        }
        if !self.asked {
            return plan.wait_seconds;
        }
        let cut = agent_wait_seconds(
            plan.wait_seconds,
            plan.timeout_seconds,
            self.call_seconds.unwrap_or(UNSET_CALL_SECONDS),
        );

        match (self.wake_wait, &self.hold_stamp) {
            (Some(_), Some(_)) if self.run.is_some_and(|found| found.detach_now) => 0,
            (Some(wake), Some(_)) => cut.min(wake),
            _ => cut,
        }
    }

    /// Why a run in the agent's call is refused: its limit does not fit inside that call.
    pub(super) fn refusal(&self, plan: &Plan) -> Option<String> {
        let call = self
            .call_seconds
            .filter(|_| self.asked && self.hold.is_none())?;

        misfit(plan.timeout_seconds, call)
    }

    fn check_of(plan: &Plan, pass_dir: &str, stamp: &str) -> Check {
        Check {
            repo: plan.target.repo.clone(),
            command: plan.command.clone(),
            stamp: stamp.to_owned(),
            pass_dir: pass_dir.to_owned(),
        }
    }

    /// False when the wake could not be recorded, so the agent is not told to end its turn.
    fn await_wake(&self, site: Site<'_>, stamp: &str, log: &mut dyn FnMut(&str)) -> bool {
        let Site {
            meta,
            plan,
            pass_dir,
        } = site;
        let recorded = wake::register(
            meta,
            &plan.target.ws,
            &self.batch,
            &Self::check_of(plan, pass_dir, stamp),
            system_clock_ms(),
        );

        if recorded {
            if let Some(run) = self.run {
                run.queued.set(true);
            }
            log(&wake::queued_message(&plan.command));
        }

        recorded
    }
}

fn live_holder(meta: &Path, plan: &Plan, hold: &Hold) -> Option<Ticket> {
    let (live, _dead) = queue::split_live(
        read_tickets(&meta.join("check-queue"), &BTreeMap::new()),
        &SystemHost,
    );

    holder_for(
        &live,
        Who {
            ws: &plan.target.ws,
            repo: &plan.target.repo,
            command: &plan.command,
        },
        hold,
    )
    .cloned()
}

/// Waits for a holder to end, or until `until_ms`. True when it ended.
fn await_holder(pid: i64, until_ms: i64) -> bool {
    let alive = |pid: i64| SystemHost.pids_alive(&[pid]).contains(&pid);

    while alive(pid) {
        let left = until_ms.saturating_sub(system_clock_ms());

        if left <= 0 {
            return false;
        }
        ob_fs::SystemPace.pause(Duration::from_millis(
            JOIN_POLL_MS.min(u64::try_from(left).unwrap_or(0)),
        ));
    }

    true
}

/// The last [`WAKE_TAIL_LINES`] lines of a failure's output.
pub(super) fn last_lines(tail: &str) -> String {
    let lines: Vec<&str> = tail.split('\n').collect();

    lines
        .get(lines.len().saturating_sub(WAKE_TAIL_LINES)..)
        .unwrap_or_default()
        .join("\n")
}

/// What a joined holder leaves for the caller.
pub(super) enum Joined {
    /// Nothing to join, or the holder left no result: queue the check here.
    Queue,
    /// The exit code to stop with.
    Done(i32),
    /// The holder ended: look for its pass or failure since this time.
    Replay { since_ms: i64 },
}

/// Join a running holder, up to the replay.
pub(super) fn before_queueing(
    site: Site<'_>,
    agent: &Agent<'_>,
    log: &mut dyn FnMut(&str),
) -> Joined {
    let Site {
        meta,
        plan,
        pass_dir,
    } = site;
    let Some(stamp) = agent.hold_stamp.as_deref().filter(|_| agent.hold.is_none()) else {
        return Joined::Queue;
    };
    let hold = Hold {
        stamp: stamp.to_owned(),
        pass_dir: pass_dir.to_owned(),
    };
    let Some(holder) = live_holder(meta, plan, &hold) else {
        return Joined::Queue;
    };

    if agent.wake_wait.is_some() && agent.await_wake(site, stamp, log) {
        return Joined::Done(75);
    }
    let joined = system_clock_ms();
    let mins = joined
        .saturating_sub(holder.queued_at_ms)
        .max(0)
        .saturating_add(30_000)
        / 60_000;

    log(&format!(
        "overbridge check: joining the detached run of this check on this exact tree, queued {mins} min ago. Not queueing it twice: {}",
        plan.command
    ));
    let seconds = if agent.asked {
        AGENT_JOIN_SECONDS
    } else {
        plan.wait_seconds.saturating_add(plan.timeout_seconds)
    };
    let until =
        joined.saturating_add(i64::try_from(seconds.saturating_mul(1_000)).unwrap_or(i64::MAX));

    if await_holder(holder.pid, until) {
        Joined::Replay { since_ms: joined }
    } else {
        log(&detached_message(&plan.command));

        Joined::Done(75)
    }
}

/// The line when a joined holder ended with no result: an agent is told to run it again, a person's run queues here.
pub(super) fn joined_without_result(
    agent: &Agent<'_>,
    plan: &Plan,
    log: &mut dyn FnMut(&str),
) -> Option<i32> {
    agent.asked.then(|| {
        log(&format!(
            "overbridge check: the detached run ended with no result (it timed out, was stopped, or files changed before its turn). Run the command again to queue it: {}",
            plan.command
        ));

        75
    })
}

/// What a detached holder starts from.
pub(super) struct Detach<'a> {
    pub(super) parsed: &'a Parsed,
    pub(super) started_ms: i64,
    pub(super) to_file: bool,
}

/// An agent's run that gave up waiting is left to a detached holder. True when it was.
pub(super) fn detach(
    site: Site<'_>,
    agent: &Agent<'_>,
    cause: &Detach<'_>,
    vars: &dyn Fn(&str) -> Option<String>,
    log: &mut dyn FnMut(&str),
) -> bool {
    let Site {
        meta,
        plan,
        pass_dir,
    } = site;
    let Some(stamp) = agent
        .hold_stamp
        .as_deref()
        .filter(|_| agent.asked && agent.hold.is_none())
    else {
        return false;
    };
    let woken = agent.wake_wait.is_some() && agent.await_wake(site, stamp, log);

    if cause.to_file && !woken {
        return false;
    }
    let hold = Hold {
        stamp: stamp.to_owned(),
        pass_dir: pass_dir.to_owned(),
    };

    if live_holder(meta, plan, &hold).is_none() {
        let stamped = Stamped {
            queued_at_ms: cause.started_ms,
            hold,
            mode: Some(cause.parsed.mode.as_str().to_owned()),
        };

        if let Err(why) = spawn_holder(plan, cause.parsed, &stamped, vars) {
            log(&format!("overbridge check: {why}"));
        }
    }
    if !woken {
        log(&detached_message(&plan.command));
    }
    if let Some(run) = agent.run {
        run.queued.set(true);
    }

    true
}

/// Why a detached holder could not be started.
#[derive(Debug)]
enum HolderError {
    /// This process's own executable or folder is unreadable.
    Env(std::io::Error),
    NoCommand,
    Start {
        command: String,
        dir: String,
        source: std::io::Error,
    },
}

impl std::fmt::Display for HolderError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Env(err) => write!(out, "{err}"),
            Self::NoCommand => write!(out, "no command"),
            Self::Start {
                command,
                dir,
                source,
            } => write!(
                out,
                "could not start the detached check ({command} in {dir}): {source}"
            ),
        }
    }
}

fn spawn_holder(
    plan: &Plan,
    parsed: &Parsed,
    stamped: &Stamped,
    vars: &dyn Fn(&str) -> Option<String>,
) -> Result<(), HolderError> {
    let this: Vec<String> = match text(vars, "OVERBRIDGE_SELF") {
        Some(own) => own.split(' ').map(str::to_owned).collect(),
        None => vec![
            std::env::current_exe()
                .map_err(HolderError::Env)?
                .to_string_lossy()
                .into_owned(),
        ],
    };
    // the resolved folder: the holder names the repo, so a relative --dir could resolve elsewhere
    let dir = parsed.dir.as_ref().map(|_| plan.inv.cwd.to_string_lossy());
    let argv = holder_argv(
        &this,
        &HolderLaunch {
            repo: &plan.target.repo,
            ws: &plan.target.ws,
            dir: dir.as_deref(),
            cmd: &parsed.command,
            timeout_seconds: parsed.timeout_seconds,
            fresh: parsed.fresh,
            force: parsed.force,
        },
    );
    let (first, rest) = argv.split_first().ok_or(HolderError::NoCommand)?;
    let cwd = std::env::current_dir().map_err(HolderError::Env)?;
    let mut cmd = Command::new(first);

    ob_spawn::scrub_command(&mut cmd)
        .args(rest)
        .current_dir(&cwd)
        .env(HOLD_ENV, stamped.to_env())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);

    cmd.spawn().map(drop).map_err(|source| HolderError::Start {
        command: first.clone(),
        dir: cwd.display().to_string(),
        source,
    })
}

/// A holder's end: its result settles the wake that awaits it, and the watch is told to tick soon.
pub(super) fn settle(meta: &Path, plan: &Plan, hold: &Stamped, code: i32, tail: &str) {
    let ended = system_clock_ms();
    let result = Settled {
        exit: i64::from(code),
        outcome: Outcome::of_exit(i64::from(code)),
        tail: tail.to_owned(),
        ended_at_ms: ended,
    };
    let check = Check {
        repo: plan.target.repo.clone(),
        command: plan.command.clone(),
        stamp: hold.hold.stamp.clone(),
        pass_dir: hold.hold.pass_dir.clone(),
    };

    if wake::record_result(meta, &plan.target.ws, &check, &result) {
        lower_watch_at(meta, ended.saturating_sub(WATCH_TICK_MS));
    }
}

/// Set the watch's next tick to no later than `at`.
fn lower_watch_at(meta: &Path, at: i64) {
    drop(ob_fs::update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), ob_fs::LockPolicy::default()),
        &ob_fs::SystemPace,
        || serde_json::json!({ "version": 1, "workspaces": {} }),
        |state: &mut serde_json::Value| -> Result<(), std::convert::Infallible> {
            let now = state
                .get("watchAt")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(0);

            if let Some(map) = state.as_object_mut() {
                map.insert("watchAt".to_owned(), serde_json::json!(now.min(at)));
            }

            Ok(())
        },
    ));
}

/// A holder that ended before its run's own settle (a reused pass or failure, a command that would
/// not start) still settles its wake. A no-op when the run settled it. A holder stopped by a signal settles nothing: the wake reports it lost.
pub(super) fn settle_early(
    meta: &Path,
    plan: &Plan,
    code: i32,
    vars: &dyn Fn(&str) -> Option<String>,
) {
    // 128 + SIGHUP, SIGINT or SIGTERM
    let signalled = matches!(code, 129 | 130 | 143);
    let Some(hold) = ob_checkq::hold::parse(text(vars, HOLD_ENV).as_deref()).filter(|_| !signalled)
    else {
        return;
    };
    let site = Site {
        meta,
        plan,
        pass_dir: &hold.hold.pass_dir,
    };
    let stored = stored_failure(
        &Stored {
            meta,
            plan,
            pass_dir: &hold.hold.pass_dir,
        },
        &hold.hold.stamp,
    );

    settle_run(site, &hold, code, "", stored);
}

/// A holder's result: the tail of a failure (its output, else the failure stored for this stamp), settled into the wake.
pub(super) fn settle_run(
    site: Site<'_>,
    hold: &Stamped,
    code: i32,
    tail: &str,
    stored: Option<String>,
) {
    let text = if code == 0 {
        String::new()
    } else {
        last_lines(&if tail.is_empty() {
            stored.unwrap_or_default()
        } else {
            tail.to_owned()
        })
    };

    settle(site.meta, site.plan, hold, code, &text);
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::misfit;

    #[rstest]
    #[case(1800, 1860, false)]
    #[case(1800, 600, true)]
    #[case(540, 600, false)]
    #[case(541, 600, true)]
    fn a_limit_must_fit_the_call(#[case] limit: u64, #[case] call: u64, #[case] refused: bool) {
        assert_eq!(misfit(limit, call).is_some(), refused);
    }
}
