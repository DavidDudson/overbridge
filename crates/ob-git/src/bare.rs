//! The bare clones under `<root>/.bare` and the worktrees cut from them (`ensureBare`, `addWorktree` and `excludeInRepo` of `src/git.ts`).
//!
//! These are the writes `overbridge add` makes, so a failure carries the text TypeScript's `must` gave: the command and what git printed.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use ob_spawn::wait_within;

/// A registered repo (`[repos.<name>]` in `repos.toml`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RepoSpec {
    pub name: String,
    pub url: String,
    pub default_branch: Option<String>,
}

/// A git command that did not succeed, worded as TypeScript's `must` words it.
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

/// Read a pipe to its end on a thread of its own, so a full pipe never stalls the child.
fn drain<Pipe: std::io::Read + Send + 'static>(pipe: Option<Pipe>) -> thread::JoinHandle<String> {
    thread::spawn(move || {
        let mut bytes = Vec::new();

        if let Some(mut open) = pipe {
            drop(open.read_to_end(&mut bytes));
        }

        String::from_utf8_lossy(&bytes).into_owned()
    })
}

/// Push the commit `sha` of `wt` to the new branch `branch` of origin, never forced.
///
/// # Errors
/// What git said when the push was refused, failed or ran past `limit`.
pub fn push_commit(wt: &Path, sha: &str, branch: &str, limit: Duration) -> Result<(), GitFailure> {
    let refspec = format!("{sha}:refs/heads/{branch}");

    must(Some(wt), &["push", "--quiet", "origin", &refspec], limit).map(drop)
}

/// Run `git` with `args` (in `cwd` when given), killed past `limit`: its trimmed stdout, or why it failed.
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
    let mut git = Command::new("git");
    git.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(dir) = cwd {
        git.current_dir(dir);
    }
    let mut child = git.spawn().map_err(|fault| failed(fault.to_string()))?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let status = wait_within(&mut child, limit);

    if status.is_none() {
        return Err(failed(format!("git timed out after {}s", limit.as_secs())));
    }
    let out = stdout.join().unwrap_or_default();
    let err = stderr.join().unwrap_or_default();

    match status {
        None => Err(failed(format!("git timed out after {}s", limit.as_secs()))),
        Some(done) if done.success() => Ok(out.trim().to_owned()),
        Some(_) => {
            let said = err.trim();

            Err(failed(
                if said.is_empty() { out.trim() } else { said }.to_owned(),
            ))
        }
    }
}

/// Run `git -C <bare clone of repo> args` under `limit`: its trimmed stdout, or why it failed.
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

/// Whether `repo`'s checkout at `dir` is on a branch other than the repo's default; a detached or missing checkout is not.
#[must_use]
pub fn on_feature_branch(root: &Path, repo: &str, dir: &Path, limit: Duration) -> bool {
    if !dir.exists() {
        return false;
    }
    let mut command = Command::new("git");

    command
        .arg("-C")
        .arg(dir)
        .args(["branch", "--show-current"]);
    let current = ob_spawn::capture(&mut command, limit)
        .ok()
        .filter(|got| got.success)
        .map(|got| got.stdout.trim().to_owned())
        .filter(|name| !name.is_empty());
    let Some(current) = current else { return false };
    let default = bare_git(root, repo, &["symbolic-ref", "--short", "HEAD"], limit)
        .map(|out| out.trim().to_owned());

    default.is_ok_and(|name| name != current)
}

/// The branch worktrees are cut from: the registered one, else the bare repo's HEAD.
///
/// # Errors
/// The `git symbolic-ref` failure when the bare repo is missing or has no HEAD.
pub fn default_branch(root: &Path, spec: &RepoSpec, limit: Duration) -> Result<String, GitFailure> {
    if let Some(branch) = spec.default_branch.as_ref().filter(|name| !name.is_empty()) {
        return Ok(branch.clone());
    }
    let bare = bare_path(root, &spec.name);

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

/// Clone `spec` as a bare repo whose remote tracks `refs/remotes/origin/*`; nothing to do when it is there. `say` is told what is cloned.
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

/// Add a detached worktree of `spec`'s default branch at `path`, cloning and fetching first.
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

/// Remove the worktree at `path` (`removeWorktree` of `src/git.ts`): git forgets it, and so does the folder. A repo with no bare clone has nothing to remove.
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

/// Add `pattern` to the `info/exclude` every worktree of `wt`'s repo shares. Idempotent; nothing happens when `wt` is not the root of a git worktree.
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
