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
    /// Untrimmed stdout of `git -C <dir> <args>` with `env` added, within `limit`; None when git fails or is too slow.
    fn raw(
        &self,
        dir: &Path,
        args: &[String],
        env: &[(&str, &str)],
        limit: Duration,
    ) -> Option<String>;
    /// The tree object of the worktree as it is now.
    fn tree(&self, dir: &Path) -> Option<String>;
    /// Whether difftastic is on PATH.
    fn difft(&self) -> bool;
    /// Whether delta is on PATH.
    fn has_delta(&self) -> bool {
        false
    }
    /// The columns of the terminal the output goes to; 80 when it is not one.
    fn columns(&self) -> usize {
        80
    }
    /// `input` through delta at `columns` wide; None when delta fails.
    fn pipe_delta(
        &self,
        _dir: &Path,
        _input: &str,
        _columns: usize,
        _side_by_side: bool,
    ) -> Option<String> {
        None
    }
}

/// Whether a program is on PATH.
fn on_path(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
}

/// Delta needs room for side-by-side; below this many columns it is turned off.
const DELTA_SIDE_BY_SIDE_MIN_COLUMNS: usize = 140;

/// The most delta may take.
const DELTA_LIMIT: Duration = Duration::from_secs(30);

/// The `git` binary.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Proc;

impl DiffGit for Proc {
    fn trimmed(&self, dir: &Path, args: &[&str]) -> Option<String> {
        crate::git::run(dir, args)
    }

    fn raw(
        &self,
        dir: &Path,
        args: &[String],
        env: &[(&str, &str)],
        limit: Duration,
    ) -> Option<String> {
        let mut child = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .envs(env.iter().copied())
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

    fn difft(&self) -> bool {
        on_path("difft")
    }

    fn columns(&self) -> usize {
        tcgetwinsize(std::io::stdout())
            .ok()
            .map_or(80, |size| usize::from(size.ws_col))
    }

    fn has_delta(&self) -> bool {
        on_path("delta")
    }

    fn pipe_delta(
        &self,
        dir: &Path,
        input: &str,
        columns: usize,
        side_by_side: bool,
    ) -> Option<String> {
        use std::io::Write as _;

        let mut child = Command::new("delta")
            // delta reads the repository's own `[delta]` settings from where it runs
            .current_dir(dir)
            .arg("--paging=never")
            .arg(format!("--width={columns}"))
            // delta has no --no-side-by-side, and the user's git config may turn it on, so the inline view removes the feature
            .arg(if side_by_side && columns >= DELTA_SIDE_BY_SIDE_MIN_COLUMNS {
                "--side-by-side"
            } else {
                "--features=-side-by-side"
            })
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        let bytes = input.as_bytes().to_vec();
        let writer = std::thread::spawn(move || stdin.write_all(&bytes).is_ok());
        let mut pipe = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();

            pipe.read_to_end(&mut buf).ok().map(|_| buf)
        });
        let status = ob_spawn::wait_within(&mut child, DELTA_LIMIT)?;
        let buf = reader.join().ok().flatten()?;

        (writer.join().ok()? && status.success())
            .then(|| String::from_utf8_lossy(&buf).into_owned())
    }
}
