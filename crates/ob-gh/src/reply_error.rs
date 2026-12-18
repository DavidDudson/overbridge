//! Why a GraphQL reply could not be read.

use serde_json::Value;

/// A reply that carries no usable data.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReplyError {
    /// GitHub's own message: the first of the reply's `errors`, or the failing alias's.
    #[error("{0}")]
    GitHub(String),
    /// No `data.search.nodes`.
    #[error("GitHub reply had no search results")]
    NoSearch,
    /// No `data.nodes`.
    #[error("GitHub reply had no pull requests")]
    NoPullRequests,
    /// No `data.repository`.
    #[error("GitHub reply had no repository")]
    NoRepository,
    /// An alias failed with no message of its own.
    #[error("GitHub error on {0}")]
    Alias(String),
}

impl ReplyError {
    /// GitHub's first error message, else `otherwise`.
    pub(crate) fn first_or(reply: &Value, otherwise: Self) -> Self {
        reply
            .pointer("/errors/0/message")
            .and_then(Value::as_str)
            .map_or(otherwise, |message| Self::GitHub(message.to_owned()))
    }
}
