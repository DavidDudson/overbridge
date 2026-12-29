//! The git worktree diff engine. Only the daemon and the CLI front build it: a client forwards and never runs git.

mod error;
mod runner;
mod worktree;

pub use error::Failure;
pub use runner::{Git, SystemGit};
pub use worktree::{DiffHost, PatchArgs, PatchKind, RepoTrees};
