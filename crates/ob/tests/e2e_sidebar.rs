//! `sidebar` in a real pane of a private tmux server: it draws the workspaces of the root's state.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// How long the pane may take to draw its first frame.
const DRAW_LIMIT: Duration = Duration::from_secs(20);

/// A private tmux server that is killed when this drops.
struct Server {
    socket: String,
}

impl Server {
    fn tmux(&self, words: &[&str]) -> Res<String> {
        let out = Command::new("tmux")
            .args(["-L", self.socket.as_str()])
            .args(words)
            .output()?;

        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The pane's text once `wanted` is on it, or the last screen seen when the limit passes.
    fn screen_with(&self, wanted: &str) -> Res<(bool, String)> {
        let started = Instant::now();

        loop {
            let screen = self.tmux(&["capture-pane", "-p", "-t", "s"])?;

            if screen.contains(wanted) || started.elapsed() > DRAW_LIMIT {
                return Ok((screen.contains(wanted), screen));
            }
            std::thread::park_timeout(Duration::from_millis(100));
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // a server that is already gone has nothing left to kill
        self.tmux(&["kill-server"]).unwrap_or_default();
    }
}

fn start(root: &Path, name: &str) -> Res<Server> {
    let server = Server {
        socket: format!("ob-sidebar-{}", std::process::id()),
    };
    let ob = env!("CARGO_BIN_EXE_ob");
    let root_var = format!("OVERBRIDGE_ROOT={}", root.display());
    let name_var = format!("OVERBRIDGE_NAME={name}");

    let shell = format!("env {root_var} {name_var} {ob} sidebar 2>&1; echo rc=$?; sleep 5");

    server.tmux(&[
        "new-session",
        "-d",
        "-x",
        "60",
        "-y",
        "20",
        "-s",
        "s",
        "sh",
        "-c",
        shell.as_str(),
    ])?;

    Ok(server)
}

#[test]
fn the_pane_draws_the_workspaces_of_the_state() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let meta = dir.path().join(".overbridge");

    std::fs::create_dir_all(&meta)?;
    std::fs::write(
        meta.join("state.json"),
        r#"{"workspaces": {"alpha-ws": {"repos": {}}, "beta-ws": {"repos": {}}}}"#,
    )?;
    let server = start(dir.path(), "alpha-ws")?;
    let (found, screen) = server.screen_with("beta-ws")?;

    assert!(found, "no workspace drawn:\n{screen}");

    Ok(())
}
