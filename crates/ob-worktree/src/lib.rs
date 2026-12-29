//! The git worktree diff engine. Only the daemon and the CLI front build it: a client forwards and never runs git.

mod error;
mod runner;
mod stamp;
mod worktree;

pub use error::Failure;
pub use runner::{Git, SystemGit};
pub use stamp::{file_stamp, git_stamp};
pub use worktree::{DiffHost, PatchArgs, PatchKind, RepoTrees};
