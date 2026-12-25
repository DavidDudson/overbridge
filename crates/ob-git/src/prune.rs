//! The git questions `icebox --prune` and `--drop-worktree` ask about a path (methods of `CliGit` in `cli.rs`, under the time limit).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracked {
    No,
    Yes,
    /// git failed or timed out.
    Unknown,
}
