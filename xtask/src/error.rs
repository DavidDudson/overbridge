//! Why the checker could not run, as opposed to a rule found broken.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum Failure {
    #[error("{path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path}: {source}")]
    Toml {
        path: String,
        #[source]
        source: Box<toml::de::Error>,
    },
    /// `cargo metadata` did not run or exited non-zero.
    #[error("cargo metadata failed: {0}")]
    Metadata(String),
    #[error("cargo metadata output: {0}")]
    Json(#[from] serde_json::Error),
}
