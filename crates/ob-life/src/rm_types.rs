//! What the `rm` steps share: the error, the claims of a workspace and the plan every step reads.

use std::path::PathBuf;
use std::time::Duration;

use ob_cli::Env;
use thiserror::Error;

/// Why a workspace was not removed.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum RemoveError {
    /// The removal stopped, or ended partly, and TypeScript words why: print it as `overbridge: <message>`.
    #[error("{0}")]
    Failed(String),
    /// Nothing was changed and this port does not serve the input: run the TypeScript CLI.
    #[error("run the TypeScript CLI")]
    NeedsTypeScript,
}

/// One repo of the workspace, as its claim says.
#[derive(Debug)]
pub(crate) struct Claim {
    pub(crate) repo: String,
    pub(crate) branch: Option<String>,
    pub(crate) pr: Option<u64>,
}

/// What every step of a removal needs.
pub(crate) struct Plan<'plan> {
    pub(crate) env: &'plan Env,
    pub(crate) var: &'plan dyn Fn(&str) -> Option<String>,
    pub(crate) ws: &'plan str,
    pub(crate) force: bool,
    pub(crate) git_limit: Duration,
    pub(crate) grace: Duration,
}

pub(crate) fn failed(text: impl Into<String>) -> RemoveError {
    RemoveError::Failed(text.into())
}

/// `<root>/<ws>/<repo>`.
pub(crate) fn tree(root: &std::path::Path, ws: &str, repo: &str) -> PathBuf {
    root.join(ws).join(repo)
}
