//! Fetching the bare clone and moving a worktree to a branch (`fetch`, `validateBranch`, `switchTo` of `src/git.ts`, and
//! the fork-PR fetch of `resolveTarget` in `src/commands.ts`).
//!
//! Failures carry the text TypeScript's `must` gave: the command and what git printed.

use std::path::Path;
use std::time::Duration;

use crate::bare::{GitFailure, RepoSpec, ensure_bare, must};

/// `git fetch origin --prune` in `spec`'s bare clone, cloning it first when it is missing.
///
/// # Errors
/// The first git command that failed.
pub fn fetch(
    root: &Path,
    spec: &RepoSpec,
    limit: Duration,
    say: &mut dyn FnMut(&str),
) -> Result<(), GitFailure> {
    let bare = ensure_bare(root, spec, limit, say)?;

    must(
        None,
        &[
            "-C",
            &bare.to_string_lossy(),
            "fetch",
            "origin",
            "--prune",
            "--quiet",
        ],
        limit,
    )?;

    Ok(())
}

/// Whether git accepts `name` as a branch name.
#[must_use]
pub fn is_branch_name(name: &str, limit: Duration) -> bool {
    must(None, &["check-ref-format", "--branch", name], limit).is_ok()
}

/// Whether `reference` names a ref of the repo `wt` belongs to.
fn has_ref(wt: &Path, reference: &str, limit: Duration) -> bool {
    must(
        None,
        &[
            "-C",
            &wt.to_string_lossy(),
            "show-ref",
            "--verify",
            "--quiet",
            reference,
        ],
        limit,
    )
    .is_ok()
}

/// Switch `wt` to `branch`: the local one if it exists, else track origin's, else create it from `base`.
///
/// # Errors
/// The `git switch` that failed.
pub fn switch_to(wt: &Path, branch: &str, base: &str, limit: Duration) -> Result<(), GitFailure> {
    let tree = wt.to_string_lossy();
    let remote = format!("origin/{branch}");

    if has_ref(wt, &format!("refs/heads/{branch}"), limit) {
        must(None, &["-C", &tree, "switch", branch], limit)?;
    } else if has_ref(wt, &format!("refs/remotes/{remote}"), limit) {
        must(
            None,
            &["-C", &tree, "switch", "-c", branch, "--track", &remote],
            limit,
        )?;
    } else {
        must(
            None,
            &["-C", &tree, "switch", "--no-track", "-c", branch, base],
            limit,
        )?;
    }

    Ok(())
}

/// Fetch the head of pull request `number` into `reference`.
///
/// # Errors
/// The `git fetch` that failed.
pub fn fetch_pull_head(
    wt: &Path,
    number: u64,
    reference: &str,
    limit: Duration,
) -> Result<(), GitFailure> {
    must(
        None,
        &[
            "-C",
            &wt.to_string_lossy(),
            "fetch",
            "--quiet",
            "origin",
            &format!("+pull/{number}/head:{reference}"),
        ],
        limit,
    )?;

    Ok(())
}
