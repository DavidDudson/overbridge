use std::num::ParseIntError;

use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdError {
    #[error("{kind} is empty")]
    Empty {
        /// Such as `workspace name`.
        kind: &'static str,
    },
    #[error("{kind} is longer than {max} bytes")]
    TooLong {
        kind: &'static str,
        /// Bytes.
        max: usize,
    },
    #[error("{kind} has invalid character {ch:?}")]
    BadChar { kind: &'static str, ch: char },
    /// About its shape, not one character.
    #[error("{kind} '{value}' is not allowed: {why}")]
    Rejected {
        kind: &'static str,
        value: String,
        why: &'static str,
    },
    #[error("{kind} is not a number: {source}")]
    NotANumber {
        kind: &'static str,
        #[source]
        source: ParseIntError,
    },
    /// GitHub numbers start at 1.
    #[error("{kind} must be above zero")]
    Zero { kind: &'static str },
}
