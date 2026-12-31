//! Time-limited `git` calls the command crates share.

use std::path::Path;
use std::time::Duration;

/// How long one git call may run before it is killed and read as failed.
const LIMIT: Duration = Duration::from_secs(10);

/// `git -C <dir> <args>`: trimmed stdout when it exits 0 inside the limit, else None.
#[must_use]
pub fn run(dir: &Path, args: &[&str]) -> Option<String> {
    ob_git::git_text(dir, args, LIMIT)
}

/// What one `git` call said: its exit, and its stdout and stderr, each trimmed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// How long a call that may reach the network (`fetch`) runs before it is killed and read as failed.
const WIDE_LIMIT: Duration = Duration::from_secs(120);

/// `git -C <dir> <args>` with both streams kept; a call past the limit, or that cannot start, is a failure.
#[must_use]
pub fn run_out(dir: &Path, args: &[&str]) -> Out {
    run_out_within(dir, args, WIDE_LIMIT)
}

/// `run_out` with a limit of the caller's choosing, for a call that may take longer than `WIDE_LIMIT`.
#[must_use]
pub fn run_out_within(dir: &Path, args: &[&str], limit: Duration) -> Out {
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
