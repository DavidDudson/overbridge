//! `overbridge explore sync <repo>`: bring the @explore tab's detached checkout of a repo to the tip of its default branch
//! (`syncExplore` of `src/explore.ts`).
//!
//! A missing checkout is added; a clean one that is already in the default branch's history is moved to the tip; local edits to
//! tracked files and local commits are left alone, with a line on stderr saying so. Untracked files never block a move.
//! Unlike TypeScript, which read every repo of `repos.toml` first, only the named repo's entry is read.

use std::path::{Path, PathBuf};

use ob_cli::Env;
use ob_stacks::worktree_path;

use crate::git::run_out;
use crate::registry::{Failed, ensure_bare};
use crate::{Exit, Io};

const USAGE: &str = "usage: overbridge explore [sync <repo>|panel <repo>|shell <repo>]";
/// The tab whose folder holds the explore checkouts.
const EXPLORE_TAB: &str = "@explore";

/// What a sync does with a checkout: add a missing one, move a clean one to the tip, and leave local edits or commits alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Add,
    Move,
    KeepDirty,
    KeepAhead,
}

/// A registered repo: its clone url and, when named, its default branch.
struct Spec {
    url: String,
    default_branch: Option<String>,
}

fn spec_of(env: &Env, repo: &str) -> Result<Spec, Failed> {
    let unknown = || {
        Failed(format!(
            "unknown repo '{repo}'; register it with `overbridge repo add {repo} <url>`"
        ))
    };
    let text =
        std::fs::read_to_string(env.root.join("repos.toml")).map_err(|_unreadable| unknown())?;
    let data: toml::Table = text
        .parse()
        .map_err(|error| Failed(format!("repos.toml: {error}")))?;
    let entry = data
        .get("repos")
        .and_then(toml::Value::as_table)
        .and_then(|repos| repos.get(repo))
        .ok_or_else(unknown)?;
    let url = entry
        .get("url")
        .and_then(toml::Value::as_str)
        .filter(|url| !url.is_empty())
        .ok_or_else(|| Failed(format!("repos.toml: repos.{repo} has no url")))?;

    Ok(Spec {
        url: url.to_owned(),
        default_branch: entry
            .get("default_branch")
            .and_then(toml::Value::as_str)
            .map(str::to_owned),
    })
}

/// `git -C <dir> <args>`: its trimmed stdout, or the failure worded as TypeScript's `must` words it.
fn must(dir: &Path, args: &[&str]) -> Result<String, Failed> {
    let done = run_out(dir, args);

    if done.ok {
        Ok(done.stdout)
    } else {
        let said = if done.stderr.is_empty() {
            &done.stdout
        } else {
            &done.stderr
        };

        Err(Failed(format!(
            "`git -C {} {}` failed:\n{said}",
            dir.display(),
            args.join(" ")
        )))
    }
}

fn bare_path(env: &Env, repo: &str) -> PathBuf {
    env.root.join(".bare").join(format!("{repo}.git"))
}

/// Sync `repo`'s checkout; a note for the panel when it was left where it is.
fn sync(env: &Env, repo: &str, err: &mut dyn std::io::Write) -> Result<Option<String>, Failed> {
    let spec = spec_of(env, repo)?;
    let bare = bare_path(env, repo);
    let dir = worktree_path(&env.root, EXPLORE_TAB, repo);
    let exists = dir.exists();

    ensure_bare(&bare, &spec.url, spec.default_branch.as_deref(), err)?;
    must(&bare, &["fetch", "origin", "--prune", "--quiet"])?;
    let default_branch = match &spec.default_branch {
        Some(named) => named.clone(),
        None => must(&bare, &["symbolic-ref", "--short", "HEAD"])?,
    };
    let tip = format!("origin/{default_branch}");
    let step = if !exists {
        Step::Add
    } else if !run_out(&dir, &["status", "--porcelain", "--untracked-files=no"])
        .stdout
        .is_empty()
    {
        Step::KeepDirty
    } else if run_out(&dir, &["merge-base", "--is-ancestor", "HEAD", &tip]).ok {
        Step::Move
    } else {
        Step::KeepAhead
    };

    match step {
        Step::Add => {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent)?;
            }
            must(
                &bare,
                &[
                    "worktree",
                    "add",
                    "--quiet",
                    "--detach",
                    &dir.display().to_string(),
                    &tip,
                ],
            )?;

            Ok(None)
        }
        Step::Move => {
            // git overwrites ignored files by default; a local ignored file the tip adds is the user's to keep
            let moved = run_out(
                &dir,
                &[
                    "checkout",
                    "--quiet",
                    "--no-overwrite-ignore",
                    "--detach",
                    &tip,
                ],
            );

            Ok((!moved.ok).then(|| format!("{repo}: could not move to {tip}: {}", moved.stderr)))
        }
        Step::KeepDirty => Ok(Some(format!("{repo} has local changes; left where it is"))),
        Step::KeepAhead => Ok(Some(format!(
            "{repo} has commits not on {tip}; left where it is"
        ))),
    }
}

/// `explore sync <repo>`: the words after `sync`.
pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let [repo] = args else {
        drop(writeln!(io.err, "overbridge: {USAGE}"));

        return Exit::Code(1);
    };

    match sync(env, repo, &mut *io.err) {
        Ok(note) => {
            if let Some(line) = note {
                drop(writeln!(io.err, "{line}"));
            }

            Exit::Code(0)
        }
        Err(Failed(why)) => {
            drop(writeln!(io.err, "overbridge: {why}"));

            Exit::Code(1)
        }
    }
}
