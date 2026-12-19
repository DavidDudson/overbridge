/// Why a config could not be read.
///
/// `refusal` is the message `ob config` prints for it, which the TypeScript CLI relayed unchanged.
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

impl ConfigError {
    /// The message `ob config` words this error with, without the `overbridge: ` prefix.
    #[must_use]
    pub fn refusal(&self) -> String {
        match self {
            Self::Defer(why) => format!("cannot judge this config: {why}"),
            Self::Rejected(text) | Self::Yaml(text) | Self::Io(text) => text.clone(),
        }
    }
}
