//! The git reads `ahead` needs, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_cli::Git as _;

/// How long one git call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(10);

/// What `ahead` reads from a worktree.
pub trait AheadGit {
    /// The branch HEAD is on, else `detached@<short sha>`.
    fn head(&self, wt: &Path) -> String;
    /// Whether `git status --porcelain` lists anything.
    fn dirty(&self, wt: &Path) -> bool;
    /// Trimmed stdout of `git -C <wt> <args>`; None when git fails.
    fn out(&self, wt: &Path, args: &[&str]) -> Option<String>;
}

/// The `git` binary, time-limited; HEAD through `ob-cli`'s in-process read.
#[derive(Debug, Clone, Copy, Default)]
pub struct GitProc;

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
