//! What the last GUI window takes with it: every hosted terminal and every other overbridge process of this root.

use std::path::Path;

use ob_proc::model::ProcInfo;
use ob_proc::old_panes::is_ob;
use ob_proc::read::Procs;
use ob_proc::tree::{ROOT_ENV, ancestry, by_pid_of};
use rustix::process::{Pid, Signal, kill_process};

use crate::handler::Core;

/// Park the hosted agents for the next window, then stop what is left running for `root`. `false`, with the
/// rest left running, when a window came back while they were stopping.
pub(crate) async fn close_down(core: &Core, root: &Path) -> bool {
    tracing::info!("the last window closed; stopping everything");
    let turn = match core.sessions() {
        Some(sessions) => sessions.park_all().await,
        None => None,
    };
    if core.windows().any_open() {
        return false;
    }
    if let Some(sessions) = core.sessions() {
        sessions.leave_parked();
    }
    drop(turn);
    if let Some(lsp) = core.lsp() {
        lsp.stop_all();
    }
    let procs = Procs::system().list_default().await.unwrap_or_default();
    for pid in strays(&procs, root, core.pid()) {
        if let Some(target) = i32::try_from(pid).ok().and_then(Pid::from_raw) {
            // it may have exited since it was listed
            kill_process(target, Signal::TERM).unwrap_or_default();
        }
    }

    true
}

/// The overbridge processes of `root`, `own` and what started it aside.
fn strays(procs: &[ProcInfo], root: &Path, own: u32) -> Vec<u32> {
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
                .is_some_and(|set| Path::new(set) == root)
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
    fn only_this_roots_overbridge_processes_are_strays() {
        let procs = [
            info(1, 0, "/bin/ob gui", "/root"),
            info(2, 1, "obd serve", "/root"),
            info(3, 2, "ob mcp", "/root"),
            info(4, 2, "/nix/x/bin/.overbridge-wrapped browser hold", "/root"),
            info(5, 2, "ob mcp", "/other"),
            info(6, 2, "node dev-server.js", "/root"),
        ];

        assert_eq!(strays(&procs, Path::new("/root"), 2), [3, 4]);
    }
}
