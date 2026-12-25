//! The reads `diff` makes of git, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_turn::snapshot::{Options, worktree_tree};
use rustix::termios::tcgetwinsize;

/// What `diff` reads from a worktree.
pub(crate) trait DiffGit {
    /// Trimmed stdout of `git -C <dir> <args>`; None when git fails.
    fn trimmed(&self, dir: &Path, args: &[&str]) -> Option<String>;
    /// Untrimmed stdout of `git -C <dir> <args>`, within `limit`; None when git fails or is too slow.
    fn raw(&self, dir: &Path, args: &[String], limit: Duration) -> Option<String>;
    /// The tree object of the worktree as it is now.
    fn tree(&self, dir: &Path) -> Option<String>;
    /// The columns of the terminal the output goes to; 80 when it is not one.
    fn columns(&self) -> usize {
        80
    }
}

/// The `git` binary.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Proc;

impl DiffGit for Proc {
    fn trimmed(&self, dir: &Path, args: &[&str]) -> Option<String> {
        crate::git::run(dir, args)
    }

    fn raw(&self, dir: &Path, args: &[String], limit: Duration) -> Option<String> {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut pipe = child.stdout.take()?;
        let started = std::time::Instant::now();
        let (sender, receiver) = std::sync::mpsc::channel();

        std::thread::spawn(move || {
            let mut buf = Vec::new();

            sender
                .send(pipe.read_to_end(&mut buf).ok().map(|_| buf))
                .unwrap_or_default();
        });
        let status = ob_spawn::wait_within(&mut child, limit)?;
        // a background process that inherited stdout keeps the pipe open past the child: only the time left is waited
        let buf = receiver
            .recv_timeout(limit.saturating_sub(started.elapsed()))
            .ok()
            .flatten()?;

        status
            .success()
            .then(|| String::from_utf8_lossy(&buf).into_owned())
    }

    fn tree(&self, dir: &Path) -> Option<String> {
        worktree_tree(dir, &Options::default())
    }

    fn columns(&self) -> usize {
        tcgetwinsize(std::io::stdout())
            .ok()
            .map_or(80, |size| usize::from(size.ws_col))
    }
}
