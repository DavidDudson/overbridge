//! The typed errors of `ob-cli`. Their text is what the command prints.

use std::path::PathBuf;

use ob_config::ConfigError;

/// Why `ext` failed.
#[derive(Debug, thiserror::Error)]
pub enum ExtError {
    /// The root config cannot be read.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// `skill-extensions` is missing or not an array.
    #[error("skill-extensions is not a list")]
    ExtensionsNotList,
    /// An entry of `skill-extensions` is not text.
    #[error("skill-extensions holds a value that is not text")]
    ExtensionNotText,
    /// A configured folder needs `HOME` to expand.
    #[error("HOME is not set")]
    NoHome,
    /// The arguments are not a known form.
    #[error("{0}")]
    Usage(&'static str),
    /// A skill or phase name is not a valid word.
    #[error("invalid {kind} name '{name}'")]
    BadName {
        /// `skill` or `phase`.
        kind: &'static str,
        /// The name as typed.
        name: String,
    },
    /// An extension file could not be read as text.
    #[error("{}: {source}", path.display())]
    Read {
        /// The file.
        path: PathBuf,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
}

/// Why `native-tools` failed.
#[derive(Debug, thiserror::Error)]
pub enum NativeToolsError {
    /// The arguments are not a known form.
    #[error("{0}")]
    Usage(&'static str),
    /// The embedded table does not parse or lacks the expected shape.
    #[error("the native-tools table is unreadable")]
    Unreadable,
    /// `coverage` cannot find the `ob` binary to ask for history.
    #[error("native-tools coverage reads `ob history`: cannot find ob")]
    NoExe,
    /// `ob history --by commands` did not run.
    #[error("cannot read `ob history --by commands`")]
    HistoryFailed,
    /// `ob history --by commands` printed something that is not JSON.
    #[error("`ob history --by commands` printed no JSON")]
    HistoryNotJson(#[source] serde_json::Error),
    /// A call count does not fit a number.
    #[error("a call count is too large")]
    CountTooLarge,
}
