//! `overbridge explore sync <repo>`: bring the @explore checkout of a repo to the tip of its default branch.
//!
//! The twin of `syncExplore` and `syncPlan` in the deleted `src/explore.ts` code: fetch (cloning the bare repo first when it is
//! missing), then add a missing checkout, move a clean one to the tip, or leave local edits and commits alone and say so on
//! stderr. A note is not a failure: the exit is 0. A git call that fails is worded as TypeScript's `must` did and exits 1.

use std::path::Path;
use std::time::Duration;

use ob_cli::Env;

use crate::git::{Out, run_out_within};
use crate::registry::{Failed, default_branch, ensure_bare, git};
use crate::{Exit, Io};

/// The checkout lives under this workspace-like folder of the root.
const EXPLORE_TAB: &str = "@explore";

/// What one git call may take: `run` of TypeScript allowed a quarter of an hour.
const LIMIT: Duration = Duration::from_mins(15);

/// What a sync does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Add,
    Move,
    KeepDirty,
    KeepAhead,
}

/// What a sync reads of an existing checkout.
#[derive(Debug, Clone, Copy)]
struct Facts {
    exists: bool,
    /// Tracked files changed; untracked files do not count, since checking out the tip keeps them.
    dirty: bool,
    /// HEAD is already in the default branch's history, so moving to its tip loses nothing.
    on_default_branch: bool,
}

/// `syncPlan`: add a missing checkout, move a clean one to the tip, and leave local edits or commits alone.
const fn plan(facts: Facts) -> Step {
    if !facts.exists {
        Step::Add
    } else if facts.dirty {
        Step::KeepDirty
    } else if facts.on_default_branch {
        Step::Move
    } else {
        Step::KeepAhead
    }
}

/// A registered repo: its url and the default branch it names, if any.
struct Spec {
    url: String,
    default_branch: Option<String>,
}

/// `getRepo`: the repo's entry in `repos.toml`. Every entry is checked, as `loadRepos` does.
fn spec_of(env: &Env, repo: &str) -> Result<Spec, Failed> {
    let text = match std::fs::read_to_string(env.root.join("repos.toml")) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(err) => return Err(Failed(format!("repos.toml: {err}"))),
    };
    let data: toml::Table =
        toml::from_str(&text).map_err(|err| Failed(format!("repos.toml: {err}")))?;
    let mut found = None;

    if let Some(toml::Value::Table(repos)) = data.get("repos") {
        for (name, entry) in repos {
            let url = entry
                .as_table()
                .and_then(|table| table.get("url"))
                .and_then(toml::Value::as_str)
                .filter(|url| !url.is_empty())
                .ok_or_else(|| Failed(format!("repos.toml: repos.{name} has no url")))?;

            if name == repo {
                found = Some(Spec {
                    url: url.to_owned(),
                    default_branch: entry
                        .get("default_branch")
                        .and_then(toml::Value::as_str)
                        .map(str::to_owned),
                });
            }
        }
    }

    found.ok_or_else(|| {
        Failed(format!(
            "unknown repo '{repo}'. Register it with `overbridge repo add {repo} <url>`"
        ))
    })
}

/// A git call that must succeed, worded as `must` worded it.
fn must(dir: &Path, args: &[&str]) -> Result<(), Failed> {
    let mut words = vec!["-C", dir.to_str().unwrap_or_default()];

    words.extend_from_slice(args);
    git(&words, LIMIT).map(drop)
}

fn out_text(out: &Out) -> &str {
    &out.stderr
}

/// Sync `repo`; the note for the panel, if there is one.
fn sync(env: &Env, repo: &str, io: &mut Io<'_>) -> Result<Option<String>, Failed> {
    let spec = spec_of(env, repo)?;
    let bare = env.root.join(".bare").join(format!("{repo}.git"));
    let dir = env.root.join(EXPLORE_TAB).join(repo);
    let exists = dir.exists();

    ensure_bare(&bare, &spec.url, spec.default_branch.as_deref(), io.err)?;

    if exists {
        must(&bare, &["fetch", "origin", "--prune", "--quiet"])?;
    }

    let tip = format!(
        "origin/{}",
        default_branch(&bare, spec.default_branch.as_deref())?
    );
    let facts = if exists {
        let status = run_out_within(
            &dir,
            &["status", "--porcelain", "--untracked-files=no"],
            LIMIT,
        );

        if !status.ok {
            return Err(Failed(format!(
                "{repo}: could not read the checkout's status: {}",
                out_text(&status)
            )));
        }

        Facts {
            exists,
            dirty: !status.stdout.is_empty(),
            on_default_branch: run_out_within(
                &dir,
                &["merge-base", "--is-ancestor", "HEAD", &tip],
                LIMIT,
            )
            .ok,
        }
    } else {
        Facts {
            exists,
            dirty: false,
            on_default_branch: true,
        }
    };

    match plan(facts) {
        Step::Add => {
            std::fs::create_dir_all(dir.parent().unwrap_or(&env.root))?;
            must(&bare, &["fetch", "origin", "--prune", "--quiet"])?;
            let path = dir.to_str().unwrap_or_default();

            must(
                &bare,
                &["worktree", "add", "--quiet", "--detach", path, &tip],
            )?;

            Ok(None)
        }
        Step::Move => {
            // git overwrites ignored files by default; a local ignored file the tip adds is the user's to keep
            let moved = run_out_within(
                &dir,
                &[
                    "checkout",
                    "--quiet",
                    "--no-overwrite-ignore",
                    "--detach",
                    &tip,
                ],
                LIMIT,
            );

            Ok((!moved.ok)
                .then(|| format!("{repo}: could not move to {tip}: {}", out_text(&moved))))
        }
        Step::KeepDirty => Ok(Some(format!(
            "{repo} has local changes. Left it where it is"
        ))),
        Step::KeepAhead => Ok(Some(format!(
            "{repo} has commits not on {tip}. Left it where it is"
        ))),
    }
}

pub(crate) fn run(env: &Env, args: &[&str], io: &mut Io<'_>) -> Exit {
    let ["sync", repo] = args else {
        return Exit::Fallback;
    };

    match sync(env, repo, io) {
        Ok(note) => {
            if let Some(note) = note {
                drop(writeln!(io.err, "{note}"));
            }

            Exit::Code(0)
        }
        Err(Failed(why)) => {
            drop(writeln!(io.err, "overbridge: {why}"));

            Exit::Code(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{Facts, Step, plan};

    #[rstest]
    #[case::missing(false, false, false, Step::Add)]
    #[case::clean_on_default(true, false, true, Step::Move)]
    #[case::dirty_wins(true, true, true, Step::KeepDirty)]
    #[case::dirty_and_ahead(true, true, false, Step::KeepDirty)]
    #[case::clean_ahead(true, false, false, Step::KeepAhead)]
    fn a_sync_loses_no_local_work(
        #[case] exists: bool,
        #[case] dirty: bool,
        #[case] on_default_branch: bool,
        #[case] want: Step,
    ) {
        assert_eq!(
            plan(Facts {
                exists,
                dirty,
                on_default_branch
            }),
            want
        );
    }
}
