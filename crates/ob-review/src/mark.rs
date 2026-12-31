//! `overbridge review mark`: record the worktree's current tree as reviewed with fixes applied, writing
//! `<meta>/review/<ws>.json` and the `markedAt` progress fact.
//!
//! An argument, no repo, git failure or unwritable store is `overbridge: <message>`, exit 1.

use std::path::{Path, PathBuf};

use ob_env::Env;
use ob_turn::snapshot::{Options, Seed, worktree_tree};
use serde_json::{Map, Value};

use super::{facts, fail, print, usage, writers};
use ob_cmd::{Exit, Io};

/// What mark reads from git and the worktree.
pub(super) struct Repo<'run> {
    /// `git -C <dir> <args>`: trimmed stdout when it exits 0.
    pub(super) git: &'run dyn Fn(&Path, &[&str]) -> Option<String>,
    /// The tree object of the worktree as it is now, untracked files included.
    pub(super) snapshot: &'run dyn Fn(&Path) -> Option<String>,
}

/// The real git, time-limited, and the snapshot seeded from HEAD.
pub(super) fn process() -> Repo<'static> {
    Repo {
        git: &|dir, args| ob_cmd::git::run(dir, args),
        snapshot: &|dir| {
            worktree_tree(
                dir,
                &Options {
                    seed: Seed::Head,
                    ..Options::default()
                },
            )
        },
    }
}

/// The trees marked reviewed, by worktree directory, in file order. None when a directory is a number-like key, which JavaScript orders first.
fn reviewed_with(file: &Path, dir: &str, marked: &str) -> Option<String> {
    let mut trees: Map<String, Value> = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|value| match value {
            Value::Object(entries) => Some(entries),
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => None,
        })
        .unwrap_or_default()
        .into_iter()
        .filter(|(_, tree)| tree.is_string())
        .collect();

    trees.insert(dir.to_owned(), Value::from(marked));

    let number_like =
        |key: &String| !key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit());

    (!trees.keys().any(number_like)).then(|| format!("{}\n", Value::Object(trees)))
}

fn repo_dir(env: &Env, repo: &Repo<'_>) -> Option<PathBuf> {
    (repo.git)(&env.cwd, &["rev-parse", "--show-toplevel"])
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

/// The tree to mark: the worktree's as it is now, or HEAD's when nothing changed.
fn marked_tree(dir: &Path, repo: &Repo<'_>) -> Option<String> {
    let tree = (repo.git)(dir, &["rev-parse", "HEAD:"]).filter(|text| !text.is_empty())?;
    let dirty = (repo.git)(dir, &["status", "--porcelain"])?;

    if dirty.is_empty() {
        Some(tree)
    } else {
        (repo.snapshot)(dir).filter(|text| !text.is_empty())
    }
}

pub(super) fn run(env: &Env, args: &[&str], io: &mut Io<'_>, repo: &Repo<'_>) -> Exit {
    if !args.is_empty() {
        return usage(io);
    }
    let Some(dir) = repo_dir(env, repo) else {
        return fail(io, "run overbridge review from inside a repo worktree");
    };
    let (Some(shown), Some(marked)) = (dir.to_str(), marked_tree(&dir, repo)) else {
        return fail(
            io,
            "could not snapshot the working tree (git failed or timed out). Rerun review mark",
        );
    };
    let ws = env.name.as_deref().filter(|name| !name.is_empty());
    let file = env
        .meta()
        .join("review")
        .join(format!("{}.json", ws.unwrap_or("none")));
    let written = reviewed_with(&file, shown, &marked).is_some_and(|text| {
        std::fs::create_dir_all(env.meta().join("review")).is_ok()
            && ob_fs::write_atomic(&file, text.as_bytes()).is_ok()
    });

    if !written || ws.is_some_and(|name| !facts::record_marked(&env.meta(), name, io.now_ms)) {
        return fail(io, "could not record the reviewed tree");
    }
    let head = (repo.git)(&dir, &["rev-parse", "HEAD"]).filter(|sha| !sha.is_empty());

    let branch = (repo.git)(&dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let base = dir
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());

    if let (Some(name), Some(sha), Some(branch)) = (ws, head, branch)
        && !writers::stamp_last_panel(&env.meta(), name, (&base, &branch), &sha, io.now_ms)
    {
        return fail(io, "could not record the fixing commit");
    }

    print(
        io,
        &format!(
            "{base}: tree {} marked reviewed",
            marked.chars().take(7).collect::<String>()
        ),
    )
}
