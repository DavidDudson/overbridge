//! Stopping what runs as a workspace before its folder goes (`stopWorkspaceAgent` and `stopLeftoverProcs` of `src/commands.ts`).

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use ob_fs::{Pace as _, SystemPace};
use ob_mux::Mux;
use ob_proc::ProcFs;
use ob_proc::model::PROC_ENV_NAMES;
use ob_proc::tree::{WorkspacePidsInput, by_pid_of, workspace_pids};
use ob_pty::supervise::{ancestry, stop_launcher_procs};
use rustix::process::{Pid, Signal, kill_process};

use crate::order::pid_alive;

/// How often the stopped processes are looked at again while they get their grace.
const POLL: Duration = Duration::from_millis(100);

/// What `stop_leftover` found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Leftover {
    /// The processes of the workspace that were signalled; none is a fine answer.
    Stopped(Vec<u32>),
    /// The process list could not be read.
    Unreadable,
}

fn signal(pid: u32, how: Signal) {
    if let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
        match kill_process(target, how) {
            // gone already, or not ours
            Ok(()) | Err(_) => {}
        }
    }
}

/// SIGTERM, then SIGKILL whatever is left after `grace`.
fn terminate(pids: &[u32], grace: Duration) {
    for pid in pids {
        signal(*pid, Signal::TERM);
    }
    let start = Instant::now();

    while start.elapsed() < grace && pids.iter().any(|pid| pid_alive(u64::from(*pid))) {
        SystemPace.pause(POLL);
    }

    for pid in pids.iter().filter(|pid| pid_alive(u64::from(**pid))) {
        signal(*pid, Signal::KILL);
    }
}

/// Close `ws`'s tab and stop its agent. Never touches the caller: not its own tab (`caller_is_ws`), and not a supervisor or agent it
/// runs under. A launcher file left by a crash can name a reused pid, so only a process carrying this workspace's
/// `OVERBRIDGE_NAME` is signalled.
pub(crate) fn stop_agent(meta: &Path, ws: &str, mux: &dyn Mux, caller_is_ws: bool) {
    if !caller_is_ws && mux.in_session() && mux.tabs().iter().any(|tab| tab == ws) {
        mux.close_tab(ws);
    }
    let Some(procfs) = ProcFs::system() else {
        return;
    };
    let mine: HashSet<u32> = procfs
        .list_env_procs("OVERBRIDGE_NAME")
        .into_iter()
        .filter(|proc| proc.env.as_deref() == Some(ws))
        .map(|proc| proc.pid)
        .collect();
    let own: HashSet<u32> = ancestry(std::process::id(), |pid| {
        procfs.read_proc(pid).map(|proc| proc.ppid)
    })
    .into_iter()
    .collect();

    stop_launcher_procs(
        meta,
        ws,
        |pid| pid_alive(u64::from(pid)) && mine.contains(&pid) && !own.contains(&pid),
        |pid| signal(pid, Signal::TERM),
    );
}

/// Stop what still runs as `ws` (apps, dev servers, daemons), so nothing writes into the folder once it is deleted.
pub(crate) fn stop_leftover(root: &Path, ws: &str, grace: Duration) -> Leftover {
    let Some(procs) =
        ProcFs::system().and_then(|procfs| procfs.list_proc_info(&PROC_ENV_NAMES, false))
    else {
        return Leftover::Unreadable;
    };
    let keep: HashSet<u32> = ob_proc::tree::ancestry(&by_pid_of(&procs), std::process::id())
        .into_iter()
        .map(|proc| proc.pid)
        .collect();
    let root_text = root.to_string_lossy();
    let pids = workspace_pids(&WorkspacePidsInput {
        procs: &procs,
        root: &root_text,
        ws,
        keep: &keep,
    });

    if !pids.is_empty() {
        terminate(&pids, grace);
    }

    Leftover::Stopped(pids)
}

/// Print what stopping the processes of `ws` did; whether the list could be read.
pub(crate) fn report_leftover(err: &mut dyn Write, ws: &str, found: &Leftover) -> bool {
    match found {
        Leftover::Unreadable => {
            drop(writeln!(
                err,
                "warning: could not list processes (ps failed or timed out), so processes of {ws} still running were not stopped; the server's reap pass stops them later"
            ));

            false
        }
        Leftover::Stopped(pids) => {
            if !pids.is_empty() {
                let listed: Vec<String> = pids.iter().map(u32::to_string).collect();
                let plural = if pids.len() == 1 { "" } else { "es" };
                drop(writeln!(
                    err,
                    "stopped {} process{plural} of {ws} ({})",
                    pids.len(),
                    listed.join(", ")
                ));
            }

            true
        }
    }
}
