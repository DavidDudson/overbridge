//! The status port: whether a tracker's item is done. A provider crate implements it and a binary injects it.

use std::path::Path;

use crate::Tickets;

/// What one tracker command said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Said {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Runs a tracker's program, the first word, in the repo's folder.
pub type Run<'a> = dyn Fn(&[&str]) -> Said + 'a;

/// Whether item `id` is done, none when it cannot be read; the error says why. The path names the repo's folder in it.
pub type Done = fn(&Tickets, &str, &Path, &Run<'_>) -> Result<Option<bool>, String>;

/// One tracker's status reads.
#[derive(Debug, Clone, Copy)]
pub struct StatusProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    pub done: Done,
}
