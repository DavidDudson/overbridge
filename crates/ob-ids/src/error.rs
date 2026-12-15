//! The one error type every identifier parse returns.

use std::num::ParseIntError;

use thiserror::Error;

/// Why a text or number is not a valid identifier of the named kind.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IdError {
    /// The text is empty.
    #[error("{kind} is empty")]
    Empty {
        /// What was being parsed, such as `workspace name`.
        kind: &'static str,
    },
    /// The text is longer than the kind allows.
    #[error("{kind} is longer than {max} bytes")]
    TooLong {
        /// What was being parsed.
        kind: &'static str,
        /// The longest allowed length in bytes.
        max: usize,
    },
    /// The text has a character the kind does not allow.
    #[error("{kind} has invalid character {ch:?}")]
    BadChar {
        /// What was being parsed.
        kind: &'static str,
        /// The offending character.
        ch: char,
    },
    /// The text breaks a rule that is about its shape, not one character.
    #[error("{kind} '{value}' is not allowed: {why}")]
    Rejected {
        /// What was being parsed.
        kind: &'static str,
        /// The rejected text.
        value: String,
        /// The rule it breaks.
        why: &'static str,
    },
    /// The text is not a whole number.
    #[error("{kind} is not a number: {source}")]
    NotANumber {
        /// What was being parsed.
        kind: &'static str,
        /// The integer parse failure.
        #[source]
        source: ParseIntError,
    },
    /// The number is zero; GitHub numbers start at 1.
    #[error("{kind} must be above zero")]
    Zero {
        /// What was being parsed.
        kind: &'static str,
    },
}
