//! Fetching the bare clone and moving a worktree to a branch, fork PR heads included.

use std::path::Path;
use std::time::Duration;

use crate::bare::{GitFailure, RepoSpec, ensure_bare, must};

/// Clones first when the bare clone is missing.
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

#[must_use]
pub fn is_branch_name(name: &str, limit: Duration) -> bool {
    must(None, &["check-ref-format", "--branch", name], limit).is_ok()
}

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

/// Whether git may run hooks. With `core.hooksPath` relative, a hook is a file of the worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hooks {
    Run,
    Off,
}

impl Hooks {
    /// Go before the git subcommand.
    #[must_use]
    pub const fn args(self) -> &'static [&'static str] {
        match self {
            Self::Run => &[],
            Self::Off => &["-c", "core.hooksPath=/dev/null"],
        }
    }
}

fn hooked(hooks: Hooks, wt: &Path, args: &[&str], limit: Duration) -> Result<(), GitFailure> {
    let tree = wt.to_string_lossy();
    let all: Vec<&str> = hooks
        .args()
        .iter()
        .copied()
        .chain(["-C", &tree])
        .chain(args.iter().copied())
        .collect();
    must(None, &all, limit)?;

    Ok(())
}

/// The local branch if it exists, else track origin's, else create it from `base`.
///
/// # Errors
/// The `git switch` that failed.
pub fn switch_to(
    wt: &Path,
    branch: &str,
    base: &str,
    hooks: Hooks,
    limit: Duration,
) -> Result<(), GitFailure> {
    let remote = format!("origin/{branch}");

    if has_ref(wt, &format!("refs/heads/{branch}"), limit) {
        hooked(hooks, wt, &["switch", branch], limit)
    } else if has_ref(wt, &format!("refs/remotes/{remote}"), limit) {
        hooked(
            hooks,
            wt,
            &["switch", "-c", branch, "--track", &remote],
            limit,
        )
    } else {
        hooked(
            hooks,
            wt,
            &["switch", "--no-track", "-c", branch, base],
            limit,
        )
    }
}

/// Leave `wt` on a detached HEAD, freeing its branch.
///
/// # Errors
/// The `git switch` that failed.
pub fn detach(wt: &Path, limit: Duration) -> Result<(), GitFailure> {
    must(
        None,
        &["-C", &wt.to_string_lossy(), "switch", "--quiet", "--detach"],
        limit,
    )?;

    Ok(())
}

/// # Errors
/// The `git fetch` that failed.
pub fn fetch_pull_head(
    wt: &Path,
    number: u64,
    reference: &str,
    hooks: Hooks,
    limit: Duration,
) -> Result<(), GitFailure> {
    hooked(
        hooks,
        wt,
        &[
            "fetch",
            "--quiet",
            "origin",
            &format!("+pull/{number}/head:{reference}"),
        ],
        limit,
    )
}
