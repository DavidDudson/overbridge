//! The git questions `icebox --prune` and `--drop-worktree` ask about a path: is it ignored, is it tracked, and what ignored
//! files would removing the worktree lose. The questions are methods of `CliGit` (`cli.rs`), each under the time limit, as `prunable` and `ignoredLeft` of `src/icebox.ts` did.

/// Whether git tracks a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracked {
    No,
    Yes,
    /// git failed or ran out of time, so it could not say.
    Unknown,
}
