//! gh-stack catalogs, as `displayStacks` in `src/stack.ts` reads them (the reading is `ob-stacks`).

use std::path::Path;

pub use ob_stacks::{Cover, Stack, containing, cover};

/// Every stack in the catalogs of bare repo `bare`, a stack listed twice once. None when TypeScript must judge:
/// a catalog or folder that cannot be read, or one whose shape is not the one gh-stack writes.
#[must_use]
pub fn read_stacks(bare: &Path) -> Option<Vec<Stack>> {
    ob_stacks::stacks_at(bare).ok()
}

/// `displayStacks` for `repo` under `root`: an unreadable worktree catalog is skipped.
///
/// # Errors
/// The shared catalog or the worktrees folder cannot be read, or the shared catalog is not shaped as gh-stack writes it.
pub fn display_stacks(root: &Path, repo: &str) -> Result<Vec<Stack>, String> {
    ob_stacks::display_stacks(root, repo).map_err(|err| err.to_string())
}
