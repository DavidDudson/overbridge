//! What the last GUI window takes with it: every hosted terminal and every other overbridge process of this root.

use std::path::Path;

use ob_proc::model::ProcInfo;
use ob_proc::old_panes::is_ob;
use ob_proc::read::Procs;
use ob_proc::tree::{ROOT_ENV, ancestry, by_pid_of};
use rustix::process::{Pid, Signal, kill_process};
use tokio::sync::OwnedSemaphorePermit;

use crate::handler::Core;

/// Park the hosted agents for the next window, then stop what is left running for `root`. `false`, with the
/// rest left running, when a window came back while they were stopping.
pub(crate) async fn close_down(core: &Core, root: &Path) -> bool {
    tracing::info!("the last window closed; stopping everything");
    let procs = Procs::system();
    // listed while the sessions still run: a job outlives its shell in a group of its own
    let jobs = match core.sessions() {
        Some(sessions) => descendants(
            &procs.list_default().await.unwrap_or_default(),
            &sessions.pids(),
        ),
        None => Vec::new(),
    };
    let Some(turn) = park(core).await else {
        return false;
    };
    let left = procs.list_default().await.unwrap_or_default();
    // looked at last, with nothing awaited between here and the signals
    if core.windows().any_open() {
        if let Some(sessions) = core.sessions() {
            sessions.reopen();
        }
        return false;
    }
    if let Some(sessions) = core.sessions() {
        sessions.leave_parked();
    }
    drop(turn);
    if let Some(lsp) = core.lsp() {
        lsp.stop_all();
    }
    terminate(&left, &jobs, (root, core.pid()));

    true
}

/// Park the hosted agents, if any are hosted; none when they could not be and keep running.
async fn park(core: &Core) -> Option<Option<OwnedSemaphorePermit>> {
    let Some(sessions) = core.sessions() else {
        return Some(None);
    };
    let parked = sessions.park_all().await;
    if parked.is_err() {
        tracing::warn!("the agents could not be parked, so they keep running");
    }

    parked.ok()
}

/// Signal the strays of `root`, and the `jobs` still in `left` as they were.
fn terminate(left: &[ProcInfo], jobs: &[(u32, String)], (root, own): (&Path, u32)) {
    let still_there = jobs.iter().filter(|(pid, command)| {
        left.iter()
            .any(|found| found.pid == *pid && found.command == *command)
    });
    for pid in strays(left, root, (own, is_default(root)))
        .into_iter()
        .chain(still_there.map(|(pid, _)| *pid))
    {
        if let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
            // it may have exited since it was listed
            kill_process(target, Signal::TERM).unwrap_or_default();
        }
    }
}

/// Every process under one of `tops`, with its command.
fn descendants(procs: &[ProcInfo], tops: &[u32]) -> Vec<(u32, String)> {
    let by_pid = by_pid_of(procs);

    procs
        .iter()
        .filter(|found| {
            ancestry(&by_pid, found.pid)
                .into_iter()
                .any(|older| older.pid != found.pid && tops.contains(&older.pid))
        })
        .map(|found| (found.pid, found.command.clone()))
        .collect()
}

/// Whether `root` is the one used when none is named. Only `/proc` tells a process that names none from one whose
/// environment was not read.
fn is_default(root: &Path) -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("HOME")
            .is_some_and(|home| same_dir(&Path::new(&home).join("workspaces"), root))
}

fn same_dir(one: &Path, other: &Path) -> bool {
    let real = |dir: &Path| dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());

    real(one) == real(other)
}

/// The overbridge processes of `root`, `own` and what started it aside. One naming no root is `root`'s when
/// `defaulted`.
fn strays(procs: &[ProcInfo], root: &Path, (own, defaulted): (u32, bool)) -> Vec<u32> {
    let keep: Vec<u32> = ancestry(&by_pid_of(procs), own)
        .into_iter()
        .map(|older| older.pid)
        .chain([own])
        .collect();

    procs
        .iter()
        .filter(|found| !keep.contains(&found.pid) && is_ob(&found.command))
        .filter(|found| {
            found
                .env
                .get(ROOT_ENV)
                .map_or(defaulted, |set| same_dir(Path::new(set), root))
        })
        .map(|found| found.pid)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(pid: u32, parent: u32, command: &str, root: &str) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: parent,
            comm: String::new(),
            command: command.to_owned(),
            cpu_percent: 0.0,
            cpu_seconds: 0.0,
            rss_kb: 0,
            elapsed_seconds: 0.0,
            env: [(ROOT_ENV.to_owned(), root.to_owned())].into(),
            cwd: None,
            proc_state: None,
        }
    }

    #[test]
    fn a_process_naming_no_root_belongs_to_the_default_one() {
        let mut unnamed = info(3, 1, "ob mcp", "/root");
        unnamed.env = std::collections::BTreeMap::new().into_iter().collect();
        let procs = [unnamed];

        assert_eq!(strays(&procs, Path::new("/root"), (2, true)), [3]);
        assert_eq!(
            strays(&procs, Path::new("/root"), (2, false)),
            Vec::<u32>::new()
        );
    }

    #[test]
    fn every_generation_under_a_session_is_its_job() {
        let procs = [
            info(1, 0, "bash", "/root"),
            info(2, 1, "sleep 9", "/root"),
            info(3, 2, "sleep 8", "/root"),
            info(4, 0, "vim", "/root"),
        ];

        let jobs: Vec<u32> = descendants(&procs, &[1])
            .into_iter()
            .map(|job| job.0)
            .collect();

        assert_eq!(jobs, [2, 3]);
    }

    #[test]
    fn only_this_roots_overbridge_processes_are_strays() {
        let procs = [
            info(1, 0, "/bin/ob gui", "/root"),
            info(2, 1, "obd serve", "/root"),
            info(3, 2, "ob mcp", "/root"),
            info(4, 2, "/nix/x/bin/.overbridge-wrapped browser hold", "/root"),
            info(5, 2, "ob mcp", "/other"),
            info(6, 2, "node dev-server.js", "/root"),
            info(7, 2, "bun other/cli.ts", "/root"),
        ];

        assert_eq!(strays(&procs, Path::new("/root"), (2, false)), [3, 4]);
    }
}
