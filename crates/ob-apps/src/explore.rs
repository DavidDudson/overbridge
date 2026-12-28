//! Where the Explore checkouts live: a detached checkout of each repo's default branch, claimed by nobody.

use std::path::{Path, PathBuf};

/// The folder of the root that holds the checkouts, and the workspace name their app records use.
pub const EXPLORE_TAB: &str = "@explore";

#[must_use]
pub fn explore_dir(root: &Path, repo: &str) -> PathBuf {
    root.join(EXPLORE_TAB).join(repo)
}
