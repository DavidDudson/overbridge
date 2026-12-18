//! Why the checker could not run (as opposed to a rule it found broken).

use thiserror::Error;

/// A failure to read or parse the inputs of the check.
#[derive(Debug, Error)]
pub enum Failure {
    /// A file or directory could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The path that failed.
        path: String,
        /// The OS error.
        #[source]
        source: std::io::Error,
    },
    /// A config file is not valid TOML of the expected shape.
    #[error("{path}: {source}")]
    Toml {
        /// The file that failed.
        path: String,
        /// The parse error.
        #[source]
        source: Box<toml::de::Error>,
    },
    /// `cargo metadata` did not run or exited non-zero.
    #[error("cargo metadata failed: {0}")]
    Metadata(String),
    /// `cargo metadata` printed something that is not the expected JSON.
    #[error("cargo metadata output: {0}")]
    Json(#[from] serde_json::Error),
}
