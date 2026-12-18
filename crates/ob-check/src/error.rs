//! The typed errors of `ob-check`. Their text is what the TypeScript `overbridge check` printed.

use std::path::PathBuf;

/// Why a `--grep` pattern is refused.
#[derive(Debug, thiserror::Error)]
#[error("--grep expects a regular expression (got '{pattern}')")]
pub struct GrepError {
    /// The pattern as typed.
    pub pattern: String,
    /// Why it does not compile.
    #[source]
    pub cause: regress::Error,
}

/// Why the spec's `shell.env` command gave no environment.
#[derive(Debug, thiserror::Error)]
pub enum CaptureError {
    /// The shell could not start.
    #[error("shell.env `{command}` failed in {}:\n{source}", dir.display())]
    Spawn {
        /// The command text.
        command: String,
        /// Where it ran.
        dir: PathBuf,
        /// The cause.
        #[source]
        source: std::io::Error,
    },
    /// The command ran and exited unsuccessfully.
    #[error("shell.env `{command}` failed in {}:\n{stderr}", dir.display())]
    Failed {
        /// The command text.
        command: String,
        /// Where it ran.
        dir: PathBuf,
        /// What it wrote to stderr, trimmed.
        stderr: String,
    },
}

/// Why a nested check could not start its command.
#[derive(Debug, thiserror::Error)]
pub(crate) enum NestedError {
    /// The plan holds no command.
    #[error("empty command")]
    Empty,
    /// The program could not start.
    #[error("{0}: {1}")]
    Spawn(String, #[source] std::io::Error),
}
