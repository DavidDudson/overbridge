//! The seam between the session logic and a real pseudo-terminal, so tests run with no process.

use std::io::{Read, Write};

use crate::error::Failure;
use crate::spec::{Size, Spawn};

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
    /// [`Failure`] when the terminal rejects the new size.
    fn resize(&self, size: Size) -> Result<(), Failure>;
    /// Signal the child and everything in its session (a dev-shell wrapper leaves the agent a grandchild).
    ///
    /// # Errors
    ///
    /// [`Failure`] when the signal cannot be delivered.
    fn signal(&self, signal: Signal) -> Result<(), Failure>;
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
pub trait Backend: Send + Sync {
    /// Start the child.
    ///
    /// # Errors
    ///
    /// [`Failure`] when the terminal cannot be opened or the child cannot be started.
    fn spawn(&self, spec: &Spawn, size: Size) -> Result<Spawned, Failure>;

    /// Start the child of session `id`. A backend that keeps the terminal beyond this process needs the name; the others ignore it.
    ///
    /// # Errors
    ///
    /// As [`Backend::spawn`].
    fn spawn_named(&self, _id: &str, spec: &Spawn, size: Size) -> Result<Spawned, Failure> {
        self.spawn(spec, size)
    }
}
