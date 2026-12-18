//! The typed errors of the daemon library.

use std::path::PathBuf;
use std::process::ExitStatus;

/// Why the watch could not read the facts of a beat.
#[derive(Debug, thiserror::Error)]
pub enum FactsError {
    /// The workspace is not in the state file.
    #[error("no workspace '{0}'")]
    NoWorkspace(String),
    /// The meta dir sits at the filesystem root.
    #[error("the meta dir has no parent")]
    NoParent,
    /// The root config cannot be loaded.
    #[error("{}: {source}", file.display())]
    Config {
        /// The root config file.
        file: PathBuf,
        /// Why it failed.
        source: ob_config::ConfigError,
    },
    /// `repos.toml` cannot be read.
    #[error("{}: {source}", path.display())]
    ReposRead {
        /// The file.
        path: PathBuf,
        /// Why it failed.
        source: std::io::Error,
    },
    /// `repos.toml` is not TOML.
    #[error("repos.toml: {0}")]
    ReposToml(#[from] toml::de::Error),
    /// A registered repo has no url.
    #[error("repos.toml: repos.{0} has no url")]
    NoUrl(String),
    /// The workspace holding a branch cannot be worked out.
    #[error(transparent)]
    Holder(#[from] ob_stacks::StackError),
    /// The snapshot is not the shape a tick reads.
    #[error(transparent)]
    Shape(serde_json::Error),
}

/// Why a child process of the watch failed.
#[derive(Debug, thiserror::Error)]
pub enum ExecError {
    /// The command line is empty.
    #[error("no command")]
    NoCommand,
    /// The program did not start.
    #[error("could not start {program}: {source}")]
    Spawn {
        /// The program.
        program: String,
        /// Why it failed.
        source: std::io::Error,
    },
    /// The program ran past its limit.
    #[error("{program} took longer than {secs}s")]
    TimedOut {
        /// The program.
        program: String,
        /// The limit.
        secs: u64,
    },
    /// Waiting for the program failed.
    #[error(transparent)]
    Wait(std::io::Error),
    /// The program exited non-zero.
    #[error("{program} exited with {status}")]
    Exited {
        /// The program.
        program: String,
        /// How it ended.
        status: ExitStatus,
    },
}

/// Why the daemon could not start.
#[derive(Debug, thiserror::Error)]
pub enum StartError {
    /// The meta dir cannot be created.
    #[error("create the meta dir")]
    MetaDir(#[source] std::io::Error),
    /// The pid file cannot be taken.
    #[error("take the pid file")]
    PidFile(#[source] std::io::Error),
    /// A stale socket cannot be removed.
    #[error("remove the stale socket")]
    StaleSocket(#[source] std::io::Error),
    /// The socket cannot be bound.
    #[error("bind {}", path.display())]
    Bind {
        /// The socket path.
        path: PathBuf,
        /// Why it failed.
        #[source]
        source: std::io::Error,
    },
    /// The socket mode cannot be set.
    #[error("chmod the socket")]
    Chmod(#[source] std::io::Error),
}
