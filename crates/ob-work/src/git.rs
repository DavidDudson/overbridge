//! The git reads `ahead` needs, behind a trait so tests inject a fake and the process boundary stays in one place.

use std::path::Path;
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
    ob_git::git_text(dir, args, LIMIT)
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

    match ob_git::run_git(Some(dir), args, limit) {
        Ok(output) => Out {
            ok: output.ok,
            stdout: output.stdout.trim().to_owned(),
            stderr: output.stderr.trim().to_owned(),
        },
        Err(ob_git::GitRunError::Start(_)) => failed("git could not start".to_owned()),
        Err(why @ ob_git::GitRunError::TooLarge(_)) => failed(why.to_string()),
        Err(ob_git::GitRunError::TimedOut) => {
            failed(format!("git timed out after {}s", limit.as_secs()))
        }
    }
}
