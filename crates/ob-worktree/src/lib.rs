//! The git worktree diff engine. Only the daemon and the CLI front build it: a client forwards and never runs git.

mod error;
mod reuse;
mod runner;
mod signal;
mod worktree;

pub use error::Failure;
pub use runner::{Git, SystemGit};
pub use signal::Signal;
pub use worktree::{DiffHost, Edited, PatchArgs, PatchKind, RepoTrees};
