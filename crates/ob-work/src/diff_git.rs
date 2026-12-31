//! The reads `diff` makes of git, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::path::Path;
use std::time::Duration;

use ob_git::GitCall;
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
        let done = GitCall::at(dir).args(args).run(limit).ok()?;

        done.ok.then_some(done.stdout)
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
