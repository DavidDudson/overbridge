//! How a launch stops.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Failure {
    /// Printed as `overbridge: <message>`, exit 1.
    #[error("{0}")]
    Message(String),
    /// The command printed its own report: exit 1 with nothing more said.
    #[error("reported")]
    Reported,
    /// Nothing was changed: this code does not read the input.
    #[error("run the TypeScript CLI")]
    Fallback,
}

impl Failure {
    pub fn say(text: impl Into<String>) -> Self {
        Self::Message(text.into())
    }
}
