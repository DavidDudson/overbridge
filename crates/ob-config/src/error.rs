/// Why a config could not be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ConfigError {
    /// The config is invalid; the text is exactly what the TypeScript parser reports.
    #[error("{0}")]
    Rejected(String),
    /// The text is not YAML (the wording differs from the TypeScript parser's).
    #[error("{0}")]
    Yaml(String),
    /// The file could not be read.
    #[error("{0}")]
    Io(String),
    /// Native code cannot judge this input; the caller falls back to the TypeScript parser.
    #[error("not judged natively: {0}")]
    Defer(String),
}
