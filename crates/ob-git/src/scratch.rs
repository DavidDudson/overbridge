//! The scratch trees of `overbridge scratch-tree` are registered in the shared bare clones.
//!
//! A workspace folder is removed only after they are unregistered.
//! Those registrations tell a workspace folder's worktrees from anything else.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::bare::bare_path;

/// From `git worktree list --porcelain`; none without a clone or when git fails.
#[must_use]
pub fn registered_worktrees(root: &Path, repo: &str, limit: Duration) -> Vec<PathBuf> {
    let bare = bare_path(root, repo);

    if !bare.exists() {
        return Vec::new();
    }
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(&bare)
        .args(["worktree", "list", "--porcelain"]);
    let Ok(listed) = ob_spawn::capture(&mut command, limit) else {
        return Vec::new();
    };

    listed
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("worktree "))
        .map(PathBuf::from)
        .collect()
}

/// Never runs the repo's hooks.
fn hookless(bare: &Path, args: &[&str], limit: Duration) -> bool {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(bare)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args);

    ob_spawn::capture(&mut command, limit).is_ok_and(|done| done.success)
}

/// `<meta>/tmp/<ws>/scratch`, only when a real folder at its own place: the agent writes in its `TMPDIR`, so a symlinked `scratch` would
/// aim every containment check wherever it points.
#[must_use]
pub fn trusted_scratch_root(meta: &Path, ws: &str) -> Option<PathBuf> {
    let base = meta.join("tmp").join(ws);
    let dir = base.join("scratch");

    if !std::fs::symlink_metadata(&dir).ok()?.is_dir() {
        return None;
    }
    let real_dir = std::fs::canonicalize(&dir).ok()?;

    (real_dir == std::fs::canonicalize(&base).ok()?.join("scratch")).then_some(real_dir)
}

/// Returns the trees that would not go. A scratch folder that is not a plain one is left alone.
#[must_use]
pub fn drop_scratch_trees(
    root: &Path,
    meta: &Path,
    repos: &[String],
    ws: &str,
    limit: Duration,
) -> Vec<String> {
    let Some(dir) = trusted_scratch_root(meta, ws) else {
        return Vec::new();
    };
    let mut stuck = Vec::new();

    for repo in repos {
        let bare = bare_path(root, repo);
        let mut removed = false;

        for worktree in registered_worktrees(root, repo, limit) {
            let Ok(tree) = std::fs::canonicalize(&worktree) else {
                continue;
            };

            if !tree.starts_with(&dir) || tree == dir {
                continue;
            }
            let path = tree.to_string_lossy();

            if hookless(&bare, &["worktree", "remove", "--force", &path], limit) {
                removed = true;
            } else {
                stuck.push(path.into_owned());
            }
        }

        if removed {
            hookless(&bare, &["worktree", "prune"], limit);
        }
    }

    stuck
}
