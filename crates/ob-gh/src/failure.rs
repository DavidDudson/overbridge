//! Why a GitHub command, read or pending-review write failed.

use ob_forge::ForgeError;

use crate::client::GhError;
use crate::light::LightError;
use crate::read_error::ReadError;
use crate::reply_error::ReplyError;

/// A failure whose text is what the user reads.
#[derive(Debug, thiserror::Error)]
pub enum GhFailure {
    /// Bad arguments or a bad request: trying it again cannot help.
    #[error("{0}")]
    Usage(String),
    /// No client could be made.
    #[error(transparent)]
    Client(#[from] GhError),
    /// A PR list query failed; `step` is the suffix that says which, or empty.
    #[error("gh api graphql failed: {source}{step}")]
    Query {
        step: &'static str,
        #[source]
        source: GhError,
    },
    /// A cached read failed.
    #[error(transparent)]
    Read(#[from] ReadError),
    /// GitHub's reply carries no usable data, or refuses.
    #[error(transparent)]
    Reply(#[from] ReplyError),
    /// A light read's reply.
    #[error(transparent)]
    Light(#[from] LightError),
    /// A reply that lacks what was asked for.
    #[error("{0}")]
    Missing(String),
    /// GitHub placed no comment: its lines are not in the diff.
    #[error("GitHub refused the comment: its lines are not in the diff")]
    NotInDiff,
    /// What an injected port or the shared store said.
    #[error("{0}")]
    Failed(String),
}

impl From<String> for GhFailure {
    fn from(text: String) -> Self {
        Self::Failed(text)
    }
}

impl From<GhFailure> for ForgeError {
    fn from(failure: GhFailure) -> Self {
        Self::Failed(failure.to_string())
    }
}

impl From<GhFailure> for String {
    fn from(failure: GhFailure) -> Self {
        failure.to_string()
    }
}
