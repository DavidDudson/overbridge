//! Git behind a trait: reads run in-process through gix where that beats the `git` CLI by at least 2x,
//! everything else (and every write) runs the CLI under a hard time limit.
//!
//! Semantics mirror `src/git.ts`: a missing worktree gets a neutral answer, and an operation that guards
//! against losing work (`has_unpushed`, `has_stash`, `contained_in_pr_head`) fails safe when git cannot tell.

mod bare;
mod cli;
mod dispatch;
mod gix_backend;
mod prune;
mod scratch;
mod switch;

pub use bare::{
    GitFailure, RepoSpec, add_worktree, bare_git, bare_path, default_branch, ensure_bare,
    exclude_in_repo, on_feature_branch, push_commit, remove_worktree,
};
pub use cli::CliGit;
pub use dispatch::{Backend, Backends, Git};
pub use gix_backend::GixGit;
pub use prune::Tracked;
pub use scratch::{drop_scratch_trees, registered_worktrees, trusted_scratch_root};
pub use switch::{fetch, fetch_pull_head, is_branch_name, switch_to};

use std::path::Path;

/// The most paths [`GitRead::changed_files`] lists by default.
pub const CHANGED_MAX: usize = 50;

/// Reads of one worktree. Every method takes the worktree path, so one value serves every workspace.
pub trait GitRead {
    /// Checked-out branch; `None` when detached, missing or git fails.
    fn current_branch(&self, wt: &Path) -> Option<String>;
    /// Branch name, `detached@<short sha>`, or `(missing)` when the worktree is gone.
    fn head(&self, wt: &Path) -> String;
    /// Full commit id HEAD points at.
    fn head_sha(&self, wt: &Path) -> Option<String>;
    /// When HEAD was committed, in ms.
    fn head_time_ms(&self, wt: &Path) -> Option<i64>;
    /// Any change `git status --porcelain` lists, untracked files included.
    fn is_dirty(&self, wt: &Path) -> bool;
    /// `git status --porcelain` lines (`XY path`) cut to `max`. A failed git reads as no changes.
    fn changed_files(&self, wt: &Path, max: usize) -> Vec<String>;
    /// True when HEAD is `pr_head` or an ancestor of it. Fetches `pr_head` from origin when the object is missing. Any git error is false.
    fn contained_in_pr_head(&self, wt: &Path, pr_head: &str) -> bool;
    /// True when a stash was made on one of `branches` or the current branch. A git error counts as a stash.
    fn has_stash(&self, wt: &Path, branches: &[Option<&str>]) -> bool;
    /// True when HEAD holds commits no remote branch has. A git error counts as unpushed; a missing worktree does not.
    fn has_unpushed(&self, wt: &Path) -> bool;
    /// How many commits HEAD holds that `reference` lacks; `None` when git cannot tell.
    fn commits_past(&self, wt: &Path, reference: &str) -> Option<u32>;
    /// Best common ancestor of two revisions.
    fn merge_base(&self, wt: &Path, left: &str, right: &str) -> Option<String>;
    /// Totals of `git diff --numstat -M base [target]`; `None` when git cannot tell.
    fn numstat(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<Numstat>;
    /// Unified diff text of `git diff -M base [target]`, no colour, no external differ, no text conversion;
    /// the input of `ob-diff`. `None` when git cannot tell.
    fn unified(&self, wt: &Path, base: &str, target: Option<&str>) -> Option<String>;
}

/// Totals from `git diff --numstat`: one row per file, `-` counts (binary files) add nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Numstat {
    pub files: usize,
    pub added: usize,
    pub deleted: usize,
}

/// Reads `git diff --numstat` output. A line that is not `<n|-><TAB><n|-><TAB>...` is skipped.
#[must_use]
pub fn parse_numstat(text: &str) -> Numstat {
    let mut total = Numstat::default();

    for line in text.split('\n') {
        let mut cols = line.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(_)) = (cols.next(), cols.next(), cols.next()) else {
            continue;
        };
        let count = |part: &str| {
            if part == "-" {
                Some(0)
            } else if !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()) {
                part.parse::<usize>().ok()
            } else {
                None
            }
        };
        let (Some(added), Some(deleted)) = (count(added), count(deleted)) else {
            continue;
        };
        total.files = total.files.saturating_add(1);
        total.added = total.added.saturating_add(added);
        total.deleted = total.deleted.saturating_add(deleted);
    }

    total
}

/// Writes. They always run the `git` CLI.
pub trait GitWrite {
    /// Fetch every remote of the bare repo or worktree.
    fn fetch(&self, wt: &Path) -> bool;
    /// Switch to `branch`: local if it exists, else track origin, else create from `base`.
    fn switch_to(&self, wt: &Path, branch: &str, base: &str) -> bool;
    /// Add a worktree of `repo` at `path` (detached HEAD at `commit_ish`).
    fn add_worktree(&self, repo: &Path, path: &Path, commit_ish: &str) -> bool;
    /// Remove the worktree at `path`.
    fn remove_worktree(&self, repo: &Path, path: &Path, force: bool) -> bool;
    /// Commit staged changes with `message`.
    fn commit(&self, wt: &Path, message: &str) -> bool;
    /// Push `branch` to origin.
    fn push(&self, wt: &Path, branch: &str) -> bool;
}
