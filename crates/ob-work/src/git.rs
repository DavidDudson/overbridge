//! The git reads `ahead` needs, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_cli::Git as _;

/// How long one git call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(10);

/// What `ahead` reads from a worktree.
pub(crate) trait AheadGit {
    /// The branch HEAD is on, else `detached@<short sha>`.
    fn head(&self, wt: &Path) -> String;
    /// Whether `git status --porcelain` lists anything.
    fn dirty(&self, wt: &Path) -> bool;
    /// Trimmed stdout of `git -C <wt> <args>`; None when git fails.
    fn out(&self, wt: &Path, args: &[&str]) -> Option<String>;
}

/// The `git` binary, time-limited; HEAD through `ob-cli`'s in-process read.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct GitProc;

impl AheadGit for GitProc {
    fn head(&self, wt: &Path) -> String {
        ob_cli::GitCli.head(wt)
    }

    fn dirty(&self, wt: &Path) -> bool {
        !ob_cli::GitCli.changed(wt).is_empty()
    }

    fn out(&self, wt: &Path, args: &[&str]) -> Option<String> {
        run(wt, args)
    }
}

/// `git -C <dir> <args>`: trimmed stdout when it exits 0 inside the limit, else None.
pub(crate) fn run(dir: &Path, args: &[&str]) -> Option<String> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let read = stdout.read_to_end(&mut buf).is_ok();
        match tx.send((read, buf)) {
            Ok(()) | Err(_) => {}
        }
    });

    let Ok((read, buf)) = rx.recv_timeout(LIMIT) else {
        match child.kill() {
            Ok(()) | Err(_) => {}
        }
        match child.wait() {
            Ok(_) | Err(_) => {}
        }
        return None;
    };
    let status = child.wait().ok()?;

    (status.success() && read).then(|| String::from_utf8_lossy(&buf).trim().to_owned())
}

/// What one `git` call said: its exit, and its stdout and stderr, each trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// How long a call that may reach the network (`fetch`) runs before it is killed and read as failed.
const WIDE_LIMIT: Duration = Duration::from_secs(120);

/// A reader thread for one pipe: its text, trimmed.
fn drain<Output: Read + Send + 'static>(pipe: Option<Output>) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();

        if let Some(mut pred) = pipe {
            drop(pred.read_to_end(&mut buf));
        }

        String::from_utf8_lossy(&buf).trim().to_owned()
    })
}

/// `git -C <dir> <args>` with both streams kept; a call past the limit, or that cannot start, is a failure.
pub(crate) fn run_out(dir: &Path, args: &[&str]) -> Out {
    run_out_within(dir, args, WIDE_LIMIT)
}

/// `run_out` with a limit of the caller's choosing, for a call that may take longer than `WIDE_LIMIT`.
pub(crate) fn run_out_within(dir: &Path, args: &[&str], limit: Duration) -> Out {
    let failed = |stderr: String| Out {
        ok: false,
        stdout: String::new(),
        stderr,
    };
    let Ok(mut child) = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return failed("git could not start".to_owned());
    };
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = ob_spawn::wait_within(&mut child, limit);
    let (stdout, stderr) = (
        stdout.join().unwrap_or_default(),
        stderr.join().unwrap_or_default(),
    );

    status.map_or_else(
        || failed(format!("git timed out after {}s", limit.as_secs())),
        |text| Out {
            ok: text.success(),
            stdout,
            stderr,
        },
    )
}
