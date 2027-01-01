//! The typed errors of the history views and the perf command.

use std::io;
use std::path::PathBuf;

use ob_fs::FsError;
use thiserror::Error;

/// The usage line for a bad argument list.
pub const USAGE: &str = "usage: overbridge history [--ws name] [--hours n] [--by repo|commands|total|type|prs|skills|queue|usage|machine|denials|errors|reviews|patterns|output|retries|repl|chains|failures|scripts|gates|asks|recommended|capacity|flaky|cache|blocked|hooks|lsp|jobs|gh|calls|context|ci|cost] [--armada name] [--group ws|workflow|job|check] [--workflow name] [--job name] [--tool bash|repl|poll|all] [--slower-than 1m] [--larger-than 50k] [--failed] [--retried] [--idle] [--all] [--json]";

/// Why a history view or the perf command failed.
#[derive(Debug, Error)]
pub enum HistoryError {
    /// A thread that reads one workspace's records panicked.
    #[error("a history reader thread panicked")]
    ReaderPanicked,
    /// A thread that computes one perf window panicked.
    #[error("a window thread panicked")]
    WindowPanicked,
    /// A file or directory could not be created or read.
    #[error("{action} {}: {source}", path.display())]
    Io {
        /// What was attempted: `create` or `read`.
        action: &'static str,
        /// The file or directory.
        path: PathBuf,
        /// The operating system's answer.
        #[source]
        source: io::Error,
    },
    /// A file could not be written by rename.
    #[error("write {}: {source}", path.display())]
    Write {
        /// The file.
        path: PathBuf,
        /// Why the write failed.
        #[source]
        source: Box<FsError>,
    },
    /// A file is not the JSON shape it should be.
    #[error("parse {}: {source}", path.display())]
    Parse {
        /// The file.
        path: PathBuf,
        /// What the parser rejected.
        #[source]
        source: serde_json::Error,
    },
    /// `--armada` named no live or closed armada.
    #[error("no armada named {0}")]
    UnknownArmada(String),
    /// A view could not be written as JSON.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// Why `views::plan` rejects a request: the usage text, with a note.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum PlanError {
    /// A bad `--hours`, an unknown view or an unknown tool.
    #[error("{}", USAGE)]
    Usage,
    /// `--slower-than` or `--larger-than` did not parse.
    #[error(
        "{}\n--slower-than takes a duration (30s, 1m), --larger-than a character count (50k)",
        USAGE
    )]
    BadMeasure,
    /// A filter was given to a view that has none.
    #[error(
        "{}\nthe filters need --by calls (--by commands takes --slower-than and --failed only)",
        USAGE
    )]
    FilterWithoutCalls,
    #[error("{}\n--group, --workflow and --job need --by ci", USAGE)]
    CiFlagWithoutCi,
    #[error("{}\n--armada needs --by cost", USAGE)]
    ArmadaWithoutCost,
}
