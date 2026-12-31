//! The git reads `ahead` needs, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::path::Path;

use ob_cli::Git as _;
pub(crate) use ob_cmd::git::{Out, run, run_out, run_out_within};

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
