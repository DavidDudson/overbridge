//! Errors of the file primitives.

use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Why the state lock could not be taken.
#[derive(Debug, Error)]
pub enum LockError {
    /// Another process held the lock for the whole wait.
    #[error("state is locked ({}); delete it if no ws command is running", path.display())]
    Held {
        /// The lock file.
        path: PathBuf,
    },
    /// The lock file could not be created, inspected or removed.
    #[error("{}: {source}", path.display())]
    Io {
        /// The lock file.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
}

/// Why a read or write of a shared file failed.
#[derive(Debug, Error)]
pub enum FsError {
    /// The operating system refused.
    #[error("{}: {source}", path.display())]
    Io {
        /// The file or folder involved.
        path: PathBuf,
        /// What the operating system said.
        source: io::Error,
    },
    /// The file held text that is not the expected JSON; it is never overwritten.
    #[error("{}: {source}", path.display())]
    Json {
        /// The file.
        path: PathBuf,
        /// What the parser said.
        source: serde_json::Error,
    },
    /// The lock was not taken.
    #[error(transparent)]
    Lock(#[from] LockError),
}

impl From<FsError> for io::Error {
    fn from(error: FsError) -> Self {
        match error {
            FsError::Io { source, .. } => source,
            other @ (FsError::Json { .. } | FsError::Lock(_)) => Self::other(other),
        }
    }
}

impl FsError {
    /// A closure that wraps an I/O error with the path it came from.
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self + '_ {
        move |source| Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }
}
