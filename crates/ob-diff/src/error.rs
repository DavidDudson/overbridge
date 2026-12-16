//! The failures of this crate.

use thiserror::Error;

/// What can go wrong inside the crate.
#[derive(Debug, Clone, Error)]
pub enum DiffError {
    /// A built-in pattern does not compile.
    #[error("built-in pattern {name} is invalid")]
    Pattern {
        /// The field name of the pattern in the crate's pattern set.
        name: &'static str,
        /// The regex engine's complaint.
        #[source]
        source: regex::Error,
    },
}
