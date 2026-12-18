//! How a command stops: with TypeScript's words, printed as `overbridge: <message>` with exit code 1.

use thiserror::Error;

/// Why a command did not finish: the message to print.
#[derive(Debug, Error)]
#[error("{0}")]
pub(crate) struct Failure(String);

impl Failure {
    pub(crate) fn say(text: impl Into<String>) -> Self {
        Self(text.into())
    }
}
