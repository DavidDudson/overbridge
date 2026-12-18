//! The seam between the session logic and a real pseudo-terminal, so tests run with no process.

use std::io::{Read, Write};

use crate::error::PtyError;
use crate::spec::{Size, SpawnSpec};

/// How a session ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<String>,
}

/// The signals the host sends a session's process group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

/// Steers a running child.
pub trait Control: Send {
    /// Resize the terminal to `size`.
    ///
    /// # Errors
    ///
    /// [`PtyError`] when the terminal rejects the new size.
    fn resize(&self, size: Size) -> Result<(), PtyError>;
    /// Signal the child and everything in its session (a dev-shell wrapper leaves the agent a grandchild).
    ///
    /// # Errors
    ///
    /// [`PtyError`] when the signal cannot be delivered.
    fn signal(&self, signal: Signal) -> Result<(), PtyError>;
}

/// Blocks until the child exits.
pub trait Waiter: Send {
    fn wait(self: Box<Self>) -> ExitInfo;
}

/// A started child: its pid, both ends of its terminal, and the handles to steer and reap it.
pub struct Spawned {
    pub pid: Option<u32>,
    pub reader: Box<dyn Read + Send>,
    pub writer: Box<dyn Write + Send>,
    pub control: Box<dyn Control>,
    pub waiter: Box<dyn Waiter>,
}

impl std::fmt::Debug for Spawned {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Spawned")
            .field("pid", &self.pid)
            .finish_non_exhaustive()
    }
}

/// Starts a child from a spec in a new terminal.
pub trait PtyBackend: Send + Sync {
    /// Start the child.
    ///
    /// # Errors
    ///
    /// [`PtyError`] when the terminal cannot be opened or the child cannot be started.
    fn spawn(&self, spec: &SpawnSpec, size: Size) -> Result<Spawned, PtyError>;
}
