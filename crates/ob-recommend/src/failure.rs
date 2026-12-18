//! The message a refused step prints after `overbridge: `.

/// Why the step stopped: the one line its caller prints on stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure(pub(crate) String);

impl From<String> for Failure {
    fn from(message: String) -> Self {
        Self(message)
    }
}
