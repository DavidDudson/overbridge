use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DecideError {
    #[error("no human token: is the daemon running?")]
    NoToken,
    #[error("the daemon is not reachable")]
    Unreachable,
    /// The daemon may have applied the decision.
    #[error("{0}")]
    Indeterminate(String),
    #[error("{0}")]
    Refused(String),
    #[error("{0}")]
    Failed(String),
}
