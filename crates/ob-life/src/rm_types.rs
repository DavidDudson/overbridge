//! What the `rm` steps share: the error, the claims of a workspace and the plan every step reads.

use std::path::PathBuf;
use std::time::Duration;

use ob_cli::Env;
use thiserror::Error;

use crate::failure::Failure;

/// Why a workspace was not removed. The text is TypeScript's wording: print it as `overbridge: <message>`.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RemoveError {
    /// The removal was refused, or stopped, or ended partly; the message says what is and is not gone.
    #[error("{0}")]
    Failed(String),
}

/// One repo of the workspace, as its claim says.
#[derive(Debug)]
pub(crate) struct Claim {
    pub(crate) repo: String,
    pub(crate) branch: Option<String>,
    pub(crate) pr: Option<u64>,
}

/// How a removal treats work that exists only on this machine.
#[derive(Clone, Copy)]
pub(crate) enum Guard<'guard> {
    /// Refuse when there is any, and stop on a failed `pre-remove` hook.
    Check,
    /// `--force`: discard it, and remove past a failed hook.
    Force,
    /// It was pushed to a backup branch. Hooks still stop the removal, and the call runs once nothing of the workspace does,
    /// just before the worktrees go.
    Backed(&'guard dyn Fn() -> Result<(), RemoveError>),
}

impl Guard<'_> {
    /// Whether a worktree goes with what it holds.
    pub(crate) const fn discards(self) -> bool {
        matches!(self, Self::Force | Self::Backed(_))
    }
}

/// What every step of a removal needs.
pub(crate) struct Plan<'plan> {
    pub(crate) env: &'plan Env,
    pub(crate) var: &'plan dyn Fn(&str) -> Option<String>,
    pub(crate) ws: &'plan str,
    pub(crate) guard: Guard<'plan>,
    pub(crate) git_limit: Duration,
    pub(crate) grace: Duration,
}

/// A failure of the shared state helpers, worded: they hand back `Fallback` for a file they cannot read or write.
pub(crate) fn from_failure(failure: Failure) -> RemoveError {
    match failure {
        Failure::Message(text) => RemoveError::Failed(text),
        Failure::Fallback => {
            failed("state.json or repos.toml cannot be read or written. Nothing was changed")
        }
        Failure::Reported => failed("the removal reported its own failure"),
    }
}

/// Why an orchestration tab is never removed.
pub(crate) fn orchestration_refusal(ws: &str) -> String {
    format!(
        "{ws} is an orchestration tab, which always stays open. It can't be removed or cleaned up"
    )
}

pub(crate) fn failed(text: impl Into<String>) -> RemoveError {
    RemoveError::Failed(text.into())
}

/// `<root>/<ws>/<repo>`.
pub(crate) fn tree(root: &std::path::Path, ws: &str, repo: &str) -> PathBuf {
    root.join(ws).join(repo)
}
