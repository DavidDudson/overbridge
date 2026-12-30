//! Stop the panes a tmux server from an older build left running, and tell the user which agents were kept.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use ob_proc::Procs;
use ob_proc::old_panes::{KeptAgent, OldPanes, Stale, old_panes};
use rustix::process::{Pid, Signal, kill_process};

/// What a pane gets to leave before it is killed.
const GRACE: Duration = Duration::from_secs(2);
const NOTICE_LIMIT: Duration = Duration::from_secs(10);
const TITLE: &str = "overbridge kept agents in an old tmux server";

/// One pass over the tmux servers started with `<meta>/tmux.conf`.
pub async fn stop_old(meta: PathBuf) {
    let found = scan(&meta).await;

    if !found.stop.is_empty() {
        tracing::info!(processes = found.stop.len(), "stopping old tmux panes");
        signal(&found.stop, Signal::TERM);
        tokio::time::sleep(GRACE).await;
        signal(&survivors(&found.stop).await, Signal::KILL);
    }
    let told = meta.join("old-tmux-agents");
    drop(tokio::task::spawn_blocking(move || report(&told, &found.agents, notify)).await);
}

async fn scan(meta: &Path) -> OldPanes {
    let conf = meta.join("tmux.conf").display().to_string();
    Procs::system()
        .list_default()
        .await
        .map_or_default(|procs| old_panes(&procs, &conf))
}

/// Those still running: a pane whose parent left is no longer under the server, so match on pid and command.
async fn survivors(sent: &[Stale]) -> Vec<Stale> {
    let procs = Procs::system().list_default().await.unwrap_or_default();
    sent.iter()
        .filter(|stale| {
            procs
                .iter()
                .any(|proc| proc.pid == stale.pid && proc.command == stale.command)
        })
        .cloned()
        .collect()
}

fn signal(processes: &[Stale], signal: Signal) {
    for stale in processes {
        if let Some(pid) = i32::try_from(stale.pid).ok().and_then(Pid::from_raw) {
            // a process that already left needs no signal
            let _sent = kill_process(pid, signal).is_ok();
        }
    }
}

/// Logs every pass that keeps an agent; tells the user only when the kept set changes.
fn report(told: &Path, agents: &[KeptAgent], notify: impl FnOnce(&str) -> bool) {
    if agents.is_empty() {
        drop(std::fs::remove_file(told));
        return;
    }
    let names = agents
        .iter()
        .map(|agent| {
            let ws = agent.ws.as_deref().unwrap_or("unknown workspace");
            format!("{ws} (pid {})", agent.pid)
        })
        .collect::<Vec<_>>()
        .join(", ");
    tracing::warn!(%names, "kept agents that still run in an old tmux server");

    if std::fs::read_to_string(told).is_ok_and(|before| before == names) {
        return;
    }
    let shown = notify(&format!(
        "Still running: {names}. Exit them in tmux (tmux attach) when they are done."
    ));
    // a notice nobody saw is tried again at the next start
    if shown && let Err(error) = std::fs::write(told, &names) {
        tracing::warn!(%error, "could not record the kept agents");
    }
}

/// Whether the desktop took the notice.
fn notify(body: &str) -> bool {
    let mut command = if cfg!(target_os = "macos") {
        let mut script = Command::new("osascript");
        // passed as arguments, so no name is read as AppleScript
        script.args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 1 of argv) with title (item 2 of argv)",
            "-e",
            "end run",
            body,
            TITLE,
        ]);
        script
    } else {
        let mut send = Command::new("notify-send");
        send.args([TITLE, body]);
        send
    };

    match ob_spawn::capture(&mut command, NOTICE_LIMIT) {
        Ok(done) if done.success => true,
        Ok(done) => {
            tracing::warn!(stderr = %done.stderr, "could not show the notification");
            false
        }
        Err(error) => {
            tracing::warn!(%error, "could not show the notification");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::os::unix::process::CommandExt as _;
    use std::process::Child;

    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn the_user_is_told_once_for_each_set_of_kept_agents() {
        let dir = tempfile::tempdir().unwrap();
        let told = dir.path().join("told");
        let shown = RefCell::new(Vec::new());
        let kept = |pid| {
            vec![KeptAgent {
                pid,
                ws: Some("w1".to_owned()),
            }]
        };

        for (agents, took) in [
            (kept(7), false),
            (kept(7), true),
            (kept(7), true),
            (Vec::new(), true),
            (kept(7), true),
        ] {
            report(&told, &agents, |body| {
                shown.borrow_mut().push(body.to_owned());
                took
            });
        }

        let notice =
            "Still running: w1 (pid 7). Exit them in tmux (tmux attach) when they are done.";
        assert_eq!(shown.into_inner(), [notice, notice, notice]);
    }

    /// A shell that looks like an old server: `ob` is a link to `sh`, so each pane runs the script its argument names.
    struct FakeServer(Child);

    impl Drop for FakeServer {
        fn drop(&mut self) {
            drop(self.0.kill());
            drop(self.0.wait());
        }
    }

    /// The Nix sandbox's `/bin/sh` is busybox, which refuses to run under another name.
    fn bash() -> PathBuf {
        std::env::split_paths(&std::env::var_os("PATH").unwrap())
            .map(|dir| dir.join("bash"))
            .find(|bash| bash.is_file())
            .unwrap()
    }

    #[tokio::test]
    async fn a_real_old_server_loses_its_view_panes_and_keeps_its_agent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::os::unix::fs::symlink(bash(), root.join("ob")).unwrap();
        for pane in ["sidebar", "claude"] {
            let script = format!("echo $$ > {pane}.pid\nwhile :; do sleep 1; done\n");
            std::fs::write(root.join(pane), script).unwrap();
        }
        let _server = FakeServer(
            Command::new(bash())
                .arg0("tmux")
                .args([
                    "-c",
                    "./ob sidebar & ./ob claude w1 & while :; do wait; sleep 1; done",
                    "-f",
                ])
                .arg(root.join("tmux.conf"))
                .current_dir(root)
                .spawn()
                .unwrap(),
        );
        let started = |pane: &str| {
            std::fs::read_to_string(root.join(format!("{pane}.pid")))
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
        };
        let both = || started("sidebar").zip(started("claude"));
        while both().is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let (sidebar, agent) = both().unwrap();
        let found = scan(root).await;

        signal(&found.stop, Signal::KILL);
        while !survivors(&found.stop)
            .await
            .iter()
            .all(|left| left.pid != sidebar)
        {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        signal(
            &[Stale {
                pid: agent,
                command: String::new(),
            }],
            Signal::KILL,
        );

        assert_eq!(
            (
                found.stop.iter().any(|left| left.pid == sidebar),
                found.agents
            ),
            (
                true,
                vec![KeptAgent {
                    pid: agent,
                    ws: Some("w1".to_owned())
                }]
            )
        );
    }
}
