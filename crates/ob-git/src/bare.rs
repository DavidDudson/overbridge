//! The bare clones under `<root>/.bare` and the worktrees cut from them.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_gitrun::{Git as GitCall, GitRunError};

use crate::{Backends, CliGit, Git, GitRead as _};

/// `[repos.<name>]` in `repos.toml`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoSpec {
    pub name: String,
    pub url: String,
    pub default_branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("`{command}` failed:\n{detail}")]
pub struct GitFailure {
    pub command: String,
    pub detail: String,
}

/// `<root>/.bare/<repo>.git`.
#[must_use]
pub fn bare_path(root: &Path, repo: &str) -> PathBuf {
    root.join(".bare").join(format!("{repo}.git"))
}

/// To a new branch of origin, never forced.
///
/// # Errors
/// What git said when the push was refused, failed or ran past `limit`.
pub fn push_commit(wt: &Path, sha: &str, branch: &str, limit: Duration) -> Result<(), GitFailure> {
    let refspec = format!("{sha}:refs/heads/{branch}");

    must(Some(wt), &["push", "--quiet", "origin", &refspec], limit).map(drop)
}

/// Stopped past `limit`; trimmed stdout.
pub(crate) fn must(
    cwd: Option<&Path>,
    args: &[&str],
    limit: Duration,
) -> Result<String, GitFailure> {
    let command = format!("git {}", args.join(" "));
    let failed = |detail: String| GitFailure {
        command: command.clone(),
        detail,
    };
    let git = GitCall::new().args(args);
    let git = match cwd {
        Some(dir) => git.current_dir(dir),
        None => git,
    };
    let done = git.run(limit).map_err(|fault| {
        failed(match fault {
            GitRunError::TimedOut => format!("git timed out after {}s", limit.as_secs()),
            GitRunError::Start(_) | GitRunError::TooLarge(_) => fault.to_string(),
        })
    })?;
    let stdout = done.stdout.trim();

    if done.ok {
        return Ok(stdout.to_owned());
    }
    let stderr = done.stderr.trim();

    Err(failed(
        if stderr.is_empty() { stdout } else { stderr }.to_owned(),
    ))
}

/// `git -C <bare clone> args` under `limit`, trimmed stdout.
///
/// # Errors
/// The git failure, or the timeout.
pub fn bare_git(
    root: &Path,
    repo: &str,
    args: &[&str],
    limit: Duration,
) -> Result<String, GitFailure> {
    let bare = bare_path(root, repo).to_string_lossy().into_owned();
    let mut all = vec!["-C", bare.as_str()];

    all.extend_from_slice(args);

    must(None, &all, limit)
}

/// A detached or missing checkout is not.
#[must_use]
pub fn on_feature_branch(root: &Path, repo: &str, dir: &Path, limit: Duration) -> bool {
    let git = Git::new(Backends::BENCHMARKED, CliGit::with_timeout(limit));
    let Some(current) = git.current_branch(dir) else {
        return false;
    };

    git.current_branch(&bare_path(root, repo))
        .is_some_and(|default| default != current)
}

/// The registered branch, else the bare repo's HEAD.
///
/// # Errors
/// The `git symbolic-ref` failure when the bare repo is missing or has no HEAD.
pub fn default_branch(root: &Path, spec: &RepoSpec, limit: Duration) -> Result<String, GitFailure> {
    if let Some(branch) = spec.default_branch.as_ref().filter(|name| !name.is_empty()) {
        return Ok(branch.clone());
    }
    let bare = bare_path(root, &spec.name);

    if let Some(branch) = ob_fs::bare_head_branch(&bare) {
        return Ok(branch);
    }

    must(
        None,
        &[
            "-C",
            &bare.to_string_lossy(),
            "symbolic-ref",
            "--short",
            "HEAD",
        ],
        limit,
    )
}

/// The clone's remote tracks `refs/remotes/origin/*`; nothing to do when it exists. `say` is told what is cloned.
///
/// # Errors
/// The first git command that failed.
pub fn ensure_bare(
    root: &Path,
    spec: &RepoSpec,
    limit: Duration,
    say: &mut dyn FnMut(&str),
) -> Result<PathBuf, GitFailure> {
    let bare = bare_path(root, &spec.name);

    if bare.exists() {
        return Ok(bare);
    }
    let bare_text = bare.to_string_lossy().into_owned();

    if let Some(parent) = bare.parent() {
        drop(fs::create_dir_all(parent));
    }
    say(&format!("cloning {} \u{2192} {bare_text}", spec.url));
    must(None, &["clone", "--bare", &spec.url, &bare_text], limit)?;
    must(
        None,
        &[
            "-C",
            &bare_text,
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
        limit,
    )?;
    must(
        None,
        &["-C", &bare_text, "fetch", "origin", "--prune", "--quiet"],
        limit,
    )?;
    let default = default_branch(root, spec, limit)?;
    let heads = must(
        None,
        &[
            "-C",
            &bare_text,
            "for-each-ref",
            "--format=%(refname:short)",
            "refs/heads",
        ],
        limit,
    )?;

    for head in heads.split('\n').filter(|name| !name.is_empty()) {
        if head != default {
            must(None, &["-C", &bare_text, "branch", "-D", head], limit)?;
        }
    }

    Ok(bare)
}

/// Detached at the default branch, cloning and fetching first.
///
/// # Errors
/// The first git command that failed.
pub fn add_worktree(
    root: &Path,
    spec: &RepoSpec,
    path: &Path,
    limit: Duration,
    say: &mut dyn FnMut(&str),
) -> Result<(), GitFailure> {
    let bare = ensure_bare(root, spec, limit, say)?;
    let bare_text = bare.to_string_lossy().into_owned();

    must(
        None,
        &["-C", &bare_text, "fetch", "origin", "--prune", "--quiet"],
        limit,
    )?;
    let origin = format!("origin/{}", default_branch(root, spec, limit)?);

    must(
        None,
        &[
            "-C",
            &bare_text,
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &path.to_string_lossy(),
            &origin,
        ],
        limit,
    )?;

    Ok(())
}

/// Git forgets it and so does the folder; a repo with no bare clone has nothing to remove.
///
/// # Errors
/// The first git command that failed.
pub fn remove_worktree(
    root: &Path,
    spec: &RepoSpec,
    path: &Path,
    force: bool,
    limit: Duration,
) -> Result<(), GitFailure> {
    let bare = bare_path(root, &spec.name);

    if !bare.exists() {
        return Ok(());
    }
    let bare_text = bare.to_string_lossy().into_owned();
    let path_text = path.to_string_lossy().into_owned();

    if path.exists() {
        let mut args = vec!["-C", bare_text.as_str(), "worktree", "remove"];

        if force {
            args.push("--force");
        }
        args.push(path_text.as_str());
        must(None, &args, limit)?;
    }
    must(None, &["-C", &bare_text, "worktree", "prune"], limit)?;

    Ok(())
}

/// The `info/exclude` is shared by every worktree of the repo. Idempotent; no-op when `wt` is not the root of a git worktree.
///
/// # Errors
/// The exclude file could not be read or written.
pub fn exclude_in_repo(wt: &Path, pattern: &str, limit: Duration) -> std::io::Result<()> {
    if !wt.join(".git").exists() {
        return Ok(());
    }
    let Ok(file) = must(
        None,
        &[
            "-C",
            &wt.to_string_lossy(),
            "rev-parse",
            "--path-format=absolute",
            "--git-path",
            "info/exclude",
        ],
        limit,
    ) else {
        return Ok(());
    };
    let file = PathBuf::from(file);
    let text = fs::read_to_string(&file).unwrap_or_default();

    if text.split('\n').any(|line| line.trim() == pattern) {
        return Ok(());
    }

    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent)?;
    }
    let lead = if text.is_empty() || text.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    let mut open = fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&file)?;

    writeln!(open, "{lead}{pattern}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grandchild_holding_stdout_does_not_outlast_the_limit() {
        let alias = "alias.hold=!sleep 5 2>/dev/null &";

        let said = must(None, &["-c", alias, "hold"], Duration::from_millis(500));

        assert_eq!(
            said.map_err(|fault| fault.detail),
            Err("git timed out after 0s".to_owned())
        );
    }
}
