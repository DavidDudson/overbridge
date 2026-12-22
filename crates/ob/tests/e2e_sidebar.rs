//! `sidebar` in a real pane of a private tmux server: it draws the workspaces of the root's state.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use rstest::rstest;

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

fn start(root: &Path, name: &str, id: &str) -> Res<Server> {
    let server = Server {
        socket: format!("ob-sidebar-{}-{id}", std::process::id()),
    };
    let ob = env!("CARGO_BIN_EXE_ob");
    let root_var = format!("OVERBRIDGE_ROOT={}", root.display());
    let name_var = format!("OVERBRIDGE_NAME={name}");

    let shell = format!(
        "env {root_var} {name_var} OVERBRIDGE_NO_SERVER=1 {ob} sidebar 2>&1; echo rc=$?; sleep 5"
    );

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
    let server = start(dir.path(), "alpha-ws", "draws")?;
    let (found, screen) = server.screen_with("beta-ws")?;

    assert!(found, "no workspace drawn:\n{screen}");

    Ok(())
}

fn git(dir: &Path, words: &[&str]) -> Res<()> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
        .args(words)
        .output()?;

    if out.status.success() {
        return Ok(());
    }

    Err(String::from_utf8_lossy(&out.stderr).into_owned().into())
}

/// A workspace `doomed-ws` with a worktree of `app` on its own branch.
fn workspace_with_a_worktree(root: &Path) -> Res<()> {
    let seed = root.join("seed");
    let meta = root.join(".overbridge");

    std::fs::create_dir_all(&seed)?;
    std::fs::create_dir_all(&meta)?;
    git(&seed, &["init", "-q", "-b", "main"])?;
    git(&seed, &["commit", "-q", "--allow-empty", "-m", "seed"])?;
    git(root, &["clone", "-q", "--bare", "seed", ".bare/app.git"])?;
    git(
        &root.join(".bare/app.git"),
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "work",
            "../../doomed-ws/app",
            "main",
        ],
    )?;
    std::fs::write(
        root.join("repos.toml"),
        format!("[repos.app]\nurl = \"{}\"\n", seed.display()),
    )?;
    std::fs::write(
        meta.join("state.json"),
        r#"{"workspaces": {"doomed-ws": {"repos": {"app": {"branch": "work"}}}}}"#,
    )?;

    Ok(())
}

#[rstest]
#[case::clean("clean", None)]
#[case::uncommitted_file("dirty", Some("notes.txt"))]
fn d_then_d_kills_the_workspace(#[case] name: &str, #[case] unsaved: Option<&str>) -> Res<()> {
    let dir = tempfile::tempdir()?;

    workspace_with_a_worktree(dir.path())?;
    if let Some(file) = unsaved {
        std::fs::write(dir.path().join("doomed-ws/app").join(file), "unsaved")?;
    }
    let server = start(dir.path(), "doomed-ws", name)?;
    let (drawn, screen) = server.screen_with("doomed-ws")?;

    assert!(drawn, "no workspace drawn:\n{screen}");
    server.tmux(&["send-keys", "-t", "s", "d"])?;
    let (armed, screen) = server.screen_with("press d again")?;

    assert!(armed, "the first d did not arm:\n{screen}");
    server.tmux(&["send-keys", "-t", "s", "d"])?;

    let folder = dir.path().join("doomed-ws");
    let started = Instant::now();

    while folder.exists() && started.elapsed() < DRAW_LIMIT {
        std::thread::park_timeout(Duration::from_millis(100));
    }
    let log = std::fs::read_to_string(dir.path().join(".overbridge/remove/doomed-ws.log"));

    assert!(!folder.exists(), "still there; worker log: {log:?}");

    Ok(())
}
