//! The ports a provider crate implements and a binary injects: how ids are written, whether an item is done and how
//! to comment on one.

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

/// How one tracker writes ids and names workspaces.
#[derive(Debug, Clone, Copy)]
pub struct Style {
    /// An id as the tracker writes it, given the block's `project`.
    pub normalize: fn(&str, &str) -> String,
    /// The workspace name template when the block sets none.
    pub workspace: fn() -> String,
    /// The default from the next major release, when it differs.
    pub next_workspace: fn() -> Option<String>,
}

/// How one tracker takes a comment on one of its items, named by an id alone.
#[derive(Debug, Clone, Copy)]
pub struct ReplyProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    /// What the refusal of an unknown target calls an item's id.
    pub label: &'static str,
    /// Whether `id` is one of its items.
    pub claims: fn(&str) -> bool,
    /// Comment `body` on item `id`.
    pub comment: fn(&str, &str, &Run<'_>) -> Said,
}

/// One tracker's status reads.
#[derive(Debug, Clone, Copy)]
pub struct StatusProvider {
    /// The `project-management.name` it serves.
    pub name: &'static str,
    pub style: Style,
    pub done: Done,
}
