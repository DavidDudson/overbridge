use std::io;
use std::path::{Path, PathBuf};

use ob_fs::{FsError, LockError};

use crate::Migration;

#[derive(Debug, thiserror::Error)]
pub enum MigrateError {
    #[error("usage: overbridge migrate [--dry-run]")]
    Usage,
    #[error(
        "migrations change your config and state, so only you may apply them. Run 'overbridge migrate' in a terminal outside Claude, or 'overbridge migrate --dry-run' here"
    )]
    AgentRefused,
    #[error(transparent)]
    Fs(#[from] FsError),
    #[error(transparent)]
    Lock(#[from] LockError),
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    /// Why a `plan` cannot say what to change.
    #[error("{0}")]
    Plan(String),
    /// Some files could not be put back.
    #[error("{cause}\ncould not put back: {}", stuck.join("; "))]
    Stuck {
        #[source]
        cause: Box<Self>,
        stuck: Vec<String>,
    },
    #[error("migration {id} failed{}: {source}\nguide: {guide}", undone(source))]
    Failed {
        id: &'static str,
        guide: &'static str,
        source: Box<Self>,
    },
}

const fn undone(source: &MigrateError) -> &'static str {
    if matches!(source, MigrateError::Stuck { .. }) {
        ""
    } else {
        " and changed nothing"
    }
}

impl MigrateError {
    pub(crate) fn io(path: &Path) -> impl FnOnce(io::Error) -> Self {
        let path = path.to_path_buf();

        move |source| Self::Io { path, source }
    }

    pub(crate) fn during(self, one: &Migration) -> Self {
        Self::Failed {
            id: one.id,
            guide: one.guide,
            source: Box::new(self),
        }
    }
}
