//! How a launch stops: with TypeScript's words, or by handing the whole command back.

use thiserror::Error;

/// Why a command did not finish.
#[derive(Debug, Error)]
pub enum Failure {
    /// TypeScript words this failure: print it as `overbridge: <message>` and exit 1.
    #[error("{0}")]
    Message(String),
    /// The command printed its own report: exit 1 with nothing more said.
    #[error("reported")]
    Reported,
    /// Nothing was changed and this port does not read the input: run the TypeScript CLI.
    #[error("run the TypeScript CLI")]
    Fallback,
}

impl Failure {
    /// A failure worded as `text`.
    pub fn say(text: impl Into<String>) -> Self {
        Self::Message(text.into())
    }
}
