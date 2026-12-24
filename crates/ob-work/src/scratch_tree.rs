//! `overbridge scratch-tree <repo> <rev> | ls | rm <path>`: a detached worktree of a repo this workspace claims, in the workspace's
//! scratch folder, for before/after measurements. It touches no branch and no claim; every run, allowed or refused, is an audit
//! record in the workspace's history. The scratch folder is trusted only as a real folder at its own place: the agent writes inside
//! it, so a symlink there would turn every containment check into a check against wherever it points.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use ob_cli::Env;

use crate::audited::{Audit, Mode700 as _, bound_workspace, fail, real_path, repos_of, words_of};
use crate::registry::Failed;
use crate::{Exit, Io};

/// Scratch trees a workspace may hold at once.
const MAX_SCRATCH_TREES: usize = 5;
/// Longest rev accepted.
const MAX_REV_LENGTH: usize = 200;
const SHORT_SHA_LENGTH: usize = 8;
const GIT_LIMIT: Duration = Duration::from_secs(120);
const USAGE: &str = "usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>";

/// A rev as one plain word git cannot read as an option or a range: refs, shas and `origin/x`.
fn plain_rev(rev: &str) -> bool {
    let mut chars = rev.chars();
    let starts_plain = chars
        .next()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_');

    rev.len() <= MAX_REV_LENGTH
        && starts_plain
        && chars.all(|ch| ch.is_ascii_alphanumeric() || "._/@^~-".contains(ch))
        && !rev.contains("..")
}

/// What a git call said: hooks of the repo never run for a scratch tree.
struct GitRun {
    ok: bool,
    stdout: String,
    stderr: String,
}

impl GitRun {
    fn first_error_line(&self) -> &str {
        self.stderr.lines().next().unwrap_or_default()
    }
}

fn git_in(bare: &Path, args: &[&str]) -> GitRun {
    let failed = |why: String| GitRun {
        ok: false,
        stdout: String::new(),
        stderr: why,
    };
    let spawned = Command::new("git")
        .arg("-C")
        .arg(bare)
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let child = match spawned {
        Ok(child) => child,
        Err(why) => return failed(why.to_string()),
    };
    let pid = child.id();
    let (sender, receiver) = std::sync::mpsc::channel();

    std::thread::spawn(move || match sender.send(child.wait_with_output()) {
        Ok(()) | Err(_) => {}
    });

    match receiver.recv_timeout(GIT_LIMIT) {
        Ok(Ok(done)) => GitRun {
            ok: done.status.success(),
            stdout: String::from_utf8_lossy(&done.stdout).trim().to_owned(),
            stderr: String::from_utf8_lossy(&done.stderr).trim().to_owned(),
        },
        Ok(Err(why)) => failed(why.to_string()),
        Err(_) => {
            match Command::new("kill").arg(pid.to_string()).status() {
                Ok(_) | Err(_) => {}
            }
            failed("timed out".to_owned())
        }
    }
}

fn bare_of(env: &Env, repo: &str) -> PathBuf {
    env.root.join(".bare").join(format!("{repo}.git"))
}

fn scratch_root(env: &Env, ws: &str) -> PathBuf {
    env.meta().join("tmp").join(ws).join("scratch")
}

/// The scratch folder with symlinks resolved, only when it is a real folder at its own place.
fn trusted_scratch_root(env: &Env, ws: &str) -> Option<PathBuf> {
    let dir = scratch_root(env, ws);

    if !std::fs::symlink_metadata(&dir).ok()?.is_dir() {
        return None;
    }
    let base = real_path(dir.parent()?)?;
    let real = real_path(&dir)?;

    (real == base.join("scratch")).then_some(real)
}

/// The scratch trees of `ws` that exist, by path.
fn scratch_trees(env: &Env, ws: &str) -> Vec<PathBuf> {
    let Some(dir) = trusted_scratch_root(env, ws) else {
        return Vec::new();
    };
    let mut names: Vec<String> = std::fs::read_dir(&dir).map_or_default(|entries| {
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect()
    });

    names.sort();
    names.iter().map(|name| dir.join(name)).collect()
}

/// Paths of the worktrees registered in `repo`'s bare clone.
fn registered_worktrees(env: &Env, repo: &str) -> Vec<PathBuf> {
    let bare = bare_of(env, repo);

    if !bare.exists() {
        return Vec::new();
    }

    git_in(&bare, &["worktree", "list", "--porcelain"])
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("worktree ").map(PathBuf::from))
        .collect()
}

/// The registered repos, in the registry's order; none when it cannot be read.
fn registry_names(env: &Env) -> Vec<String> {
    std::fs::read_to_string(env.root.join("repos.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|table| match table.get("repos") {
            Some(toml::Value::Table(repos)) => Some(repos.keys().cloned().collect()),
            _ => None,
        })
        .unwrap_or_default()
}

fn is_sha(text: &str) -> bool {
    (40..=64).contains(&text.len())
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Add a detached worktree of `repo` at `rev` for `ws`: its path and the target of the audit record, or the reason it was refused.
fn create(env: &Env, ws: &str, repo: &str, rev: &str) -> Result<(PathBuf, String), Failed> {
    let repos = repos_of(env, ws)?;

    if !repos.iter().any(|have| have == repo) {
        return Err(Failed(format!("{repo} is not a repo of {ws}")));
    }
    if !plain_rev(rev) {
        return Err(Failed(format!(
            "{rev} is not a plain branch, tag or commit"
        )));
    }
    let bare = bare_of(env, repo);

    if !bare.exists() {
        return Err(Failed(format!("{repo} has no clone here")));
    }
    let resolved = git_in(
        &bare,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            "--end-of-options",
            &format!("{rev}^{{commit}}"),
        ],
    );

    if !resolved.ok || !is_sha(&resolved.stdout) {
        return Err(Failed(format!(
            "{rev} is not a commit in {repo}. If it is new, fetch it first"
        )));
    }
    let dir = scratch_root(env, ws);

    if dir.exists() && trusted_scratch_root(env, ws).is_none() {
        return Err(Failed(format!(
            "{} is not a plain folder. Remove it by hand",
            dir.display()
        )));
    }
    if scratch_trees(env, ws).len() >= MAX_SCRATCH_TREES {
        return Err(Failed(format!(
            "{MAX_SCRATCH_TREES} scratch trees exist. Remove one with overbridge scratch-tree rm <path>"
        )));
    }
    let stem = format!(
        "{repo}-{}",
        resolved.stdout.get(..SHORT_SHA_LENGTH).unwrap_or_default()
    );
    let mut name = stem.clone();
    let mut counter = 2_u32;

    while dir.join(&name).exists() {
        name = format!("{stem}-{counter}");
        counter = counter.wrapping_add(1);
    }
    let path = dir.join(&name);

    std::fs::DirBuilder::new()
        .recursive(true)
        .mode_700()
        .create(&dir)?;
    let added = git_in(
        &bare,
        &[
            "worktree",
            "add",
            "--quiet",
            "--detach",
            &path.display().to_string(),
            &resolved.stdout,
        ],
    );

    if !added.ok {
        return Err(Failed(format!(
            "git worktree add failed: {}",
            added.first_error_line()
        )));
    }

    Ok((path, format!("{repo} {rev} -> {name}")))
}

/// Remove one of `ws`'s scratch trees; only a direct child of its scratch folder can be named. The tree and the audit target.
fn remove(env: &Env, ws: &str, given: &str) -> Result<(PathBuf, String), Failed> {
    let not_ours = || {
        Failed(format!(
            "{given} is not one of this workspace's scratch trees"
        ))
    };
    let absolute = if Path::new(given).is_absolute() {
        PathBuf::from(given)
    } else {
        env.cwd.join(given)
    };
    let (Some(dir), Some(tree)) = (trusted_scratch_root(env, ws), real_path(&absolute)) else {
        return Err(not_ours());
    };

    if !tree.starts_with(&dir)
        || tree == dir
        || real_path(&tree.join("..")).as_deref() != Some(dir.as_path())
    {
        return Err(not_ours());
    }
    let repo = registry_names(env)
        .into_iter()
        .find(|name| {
            registered_worktrees(env, name)
                .iter()
                .any(|worktree| real_path(worktree).as_deref() == Some(tree.as_path()))
        })
        .ok_or_else(|| Failed(format!("{given} is not a registered worktree")))?;
    let bare = bare_of(env, &repo);
    let removed = git_in(
        &bare,
        &["worktree", "remove", "--force", &tree.display().to_string()],
    );

    if !removed.ok {
        return Err(Failed(format!(
            "git worktree remove failed: {}",
            removed.first_error_line()
        )));
    }
    git_in(&bare, &["worktree", "prune"]);
    let name = tree
        .file_name()
        .map_or_default(|last| last.to_string_lossy().into_owned());

    Ok((tree, format!("{repo} {name}")))
}

/// `overbridge scratch-tree`.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let words = match words_of(args) {
        Ok(words) => words,
        Err(Failed(why)) => return fail(io, &why),
    };
    let ws = match bound_workspace(env) {
        Ok(ws) => ws,
        Err(Failed(why)) => return fail(io, &why),
    };
    let audit = Audit {
        history: env.meta().join("history"),
        ws,
        now_ms: io.now_ms,
        action: "scratch-tree",
    };

    match words.as_slice() {
        ["ls"] => {
            let listed: Vec<String> = scratch_trees(env, ws)
                .iter()
                .map(|tree| tree.display().to_string())
                .collect();

            drop(writeln!(io.out, "{}", listed.join("\n")));
            Exit::Code(0)
        }
        ["rm", given] => {
            let audit = Audit {
                action: "scratch-remove",
                ..audit
            };

            match remove(env, ws, given) {
                Ok((tree, target)) => {
                    audit.record(&target, true, None, io.err);
                    drop(writeln!(io.out, "removed {}", tree.display()));
                    Exit::Code(0)
                }
                Err(Failed(why)) => {
                    audit.record(given, false, Some(&why), io.err);
                    fail(io, &why)
                }
            }
        }
        [repo, rev] => match create(env, ws, repo, rev) {
            Ok((path, target)) => {
                audit.record(&target, true, None, io.err);
                drop(writeln!(io.out, "{}", path.display()));
                Exit::Code(0)
            }
            Err(Failed(why)) => {
                audit.record(&format!("{repo} {rev}"), false, Some(&why), io.err);
                fail(io, &why)
            }
        },
        _ => fail(io, USAGE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rev_is_one_plain_word() {
        let long = "a".repeat(MAX_REV_LENGTH + 1);
        let table = [
            ("origin/main", true),
            ("v1.2.3", true),
            ("HEAD~2", true),
            ("feat@{u}", false),
            ("--help", false),
            ("-x", false),
            ("main..HEAD", false),
            ("", false),
            ("a b", false),
            (long.as_str(), false),
        ];

        for (rev, plain) in table {
            assert_eq!(plain_rev(rev), plain, "{rev}");
        }
    }

    #[test]
    fn only_a_full_hex_sha_counts() {
        assert!(is_sha(&"a1".repeat(20)));
        assert!(!is_sha(&"a1".repeat(19)));
        assert!(!is_sha(&"A1".repeat(20)));
    }
}
