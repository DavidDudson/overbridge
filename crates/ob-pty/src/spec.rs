//! What to run: the server builds it, the host only runs it.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::PtyError;

/// The agent's argv, its extra environment and its working directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpawnSpec {
    pub argv: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    pub cwd: PathBuf,
}

impl SpawnSpec {
    /// The program to run.
    ///
    /// # Errors
    ///
    /// [`PtyError::EmptyArgv`] when `argv` is empty.
    pub fn program(&self) -> Result<&str, PtyError> {
        self.argv
            .first()
            .map(String::as_str)
            .ok_or(PtyError::EmptyArgv)
    }
}

/// Terminal size in cells.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Size {
    pub rows: u16,
    pub cols: u16,
}

impl Default for Size {
    fn default() -> Self {
        Self { rows: 24, cols: 80 }
    }
}
