use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecideError {
    #[error("no human token: check that the server is running")]
    NoToken,
    #[error("the server is not reachable")]
    Unreachable,
    /// No trustworthy answer: the daemon may have applied the decision.
    #[error("{0}")]
    Indeterminate(String),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}
