//! The reads `diff` makes of git, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_turn::snapshot::{Options, worktree_tree};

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
}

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
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();

            pipe.read_to_end(&mut buf).ok().map(|_| buf)
        });
        let status = ob_spawn::wait_within(&mut child, limit)?;
        let buf = reader.join().ok().flatten()?;

        status
            .success()
            .then(|| String::from_utf8_lossy(&buf).into_owned())
    }

    fn tree(&self, dir: &Path) -> Option<String> {
        worktree_tree(dir, &Options::default())
    }

    fn difft(&self) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|path| std::env::split_paths(&path).any(|dir| dir.join("difft").is_file()))
    }
}
