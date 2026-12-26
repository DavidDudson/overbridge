//! The PTY seam, so tests run with no process.

use std::io::{BufRead, Write};

use crate::error::Failure;
use crate::spec::{Size, Spawn};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitInfo {
    pub code: Option<i32>,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Term,
    Kill,
}

pub trait Control: Send {
    /// # Errors
    /// [`Failure`] when the terminal rejects the new size.
    fn resize(&self, size: Size) -> Result<(), Failure>;
    /// Signals the child and everything in its session (a dev-shell wrapper leaves the agent a grandchild).
    ///
    /// # Errors
    /// [`Failure`] when the signal cannot be delivered.
    fn signal(&self, signal: Signal) -> Result<(), Failure>;
}

pub trait Waiter: Send {
    fn wait(self: Box<Self>) -> ExitInfo;
}

pub struct Spawned {
    pub pid: Option<u32>,
    /// Each filled buffer reaches clients as one chunk.
    pub reader: Box<dyn BufRead + Send>,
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

pub trait Backend: Send + Sync {
    /// # Errors
    /// [`Failure`] when the terminal cannot be opened or the child cannot be started.
    fn spawn(&self, spec: &Spawn, size: Size) -> Result<Spawned, Failure>;

    /// A backend that keeps the terminal beyond this process needs `id`; the others ignore it.
    ///
    /// # Errors
    /// As [`Backend::spawn`].
    fn spawn_named(&self, _id: &str, spec: &Spawn, size: Size) -> Result<Spawned, Failure> {
        self.spawn(spec, size)
    }
}
