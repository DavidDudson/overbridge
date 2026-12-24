//! Why the daemon did not decide a proposal; the pane shows it.

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecideError {
    #[error("no human token. Is the daemon running?")]
    NoToken,
    #[error("the daemon is not reachable")]
    Unreachable,
    /// No answer that can be trusted: the daemon may have applied the decision.
    #[error("{0}")]
    Indeterminate(String),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}
