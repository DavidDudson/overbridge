use thiserror::Error;

#[derive(Debug, Clone, Error)]
pub enum DiffError {
    #[error("built-in pattern {name} is invalid")]
    Pattern {
        /// The field name of the pattern in the crate's pattern set.
        name: &'static str,
        #[source]
        source: regex::Error,
    },
}
