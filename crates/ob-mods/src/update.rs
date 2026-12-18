//! `overbridge mods update [name]`: fast-forward each git mod (or only `name`) and check it again.

use std::fs;
use std::path::Path;

use crate::Env;
use crate::check::check_mod;
use crate::failure::Failure;
use crate::folder::{Mod, Source, list_mods};
use crate::market::{Change, rewrite};

/// The outcome of updating one mod. `Kept` failed but stays on the version that passed (a failed pull, or a reset); `Failed` no longer loads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Updated,
    Skipped,
    Kept,
    Failed,
}

impl Outcome {
    const fn word(self) -> &'static str {
        match self {
            Self::Updated => "updated",
            Self::Skipped => "skipped",
            Self::Kept => "kept",
            Self::Failed => "failed",
        }
    }
}

/// What updating one mod did, and the text that explains it.
struct Result {
    outcome: Outcome,
    detail: String,
}

fn said(outcome: Outcome, detail: impl Into<String>) -> Result {
    Result {
        outcome,
        detail: detail.into(),
    }
}

/// Check a mod that has no git history to pull (a link or a plain folder), so the marketplace can list it.
fn recheck(env: &Env<'_>, dir: &Path, found: &Mod) -> Result {
    let why = if found.source == Source::Link {
        format!(
            "linked to {}; edit it there",
            fs::read_link(&found.dir).map_or_default(|target| target.display().to_string())
        )
    } else {
        "not a git checkout".to_owned()
    };

    match check_mod(env, dir, &found.dir, &found.folder) {
        None => said(Outcome::Skipped, why),
        Some(problem) => said(Outcome::Failed, format!("{why}, and {problem}")),
    }
}

/// Pull a git mod and check it again; a pull that fails the checks is reset to the commit that passed.
fn update_one(env: &Env<'_>, dir: &Path, found: &Mod) -> Result {
    if found.source != Source::Git {
        return recheck(env, dir, found);
    }
    let cwd = Some(found.dir.as_path());
    let before = env.runner.run(&["git", "rev-parse", "HEAD"], cwd);
    let pull = env.runner.run(&["git", "pull", "--ff-only"], cwd);

    if !pull.ok {
        return said(
            Outcome::Kept,
            format!(
                "git pull --ff-only failed, so it stays on the commit that passed: {}",
                pull.combined()
            ),
        );
    }
    let Some(problem) = check_mod(env, dir, &found.dir, &found.folder) else {
        return said(
            Outcome::Updated,
            pull.stdout.trim().lines().next_back().unwrap_or_default(),
        );
    };
    let head = before.stdout.trim();
    let after = env.runner.run(&["git", "rev-parse", "HEAD"], cwd);

    if !(before.ok && !head.is_empty() && head != after.stdout.trim()) {
        return said(Outcome::Failed, format!("{problem}; it no longer loads"));
    }
    // --keep moves HEAD back but keeps local edits to the clone, and refuses when they would conflict
    if env.runner.run(&["git", "reset", "--keep", head], cwd).ok {
        said(
            Outcome::Kept,
            format!("pulled, but {problem}; reset to {head}, the last commit that passed"),
        )
    } else {
        said(
            Outcome::Failed,
            format!("pulled, but {problem}; could not reset it, so it no longer loads"),
        )
    }
}

/// Update the mods in `dir`: how many failed or were kept back.
pub(crate) fn update(
    env: &Env<'_>,
    dir: &Path,
    name: Option<&str>,
    out: &mut Vec<String>,
) -> core::result::Result<usize, Failure> {
    let mods: Vec<Mod> = list_mods(dir)
        .into_iter()
        .filter(|found| name.is_none_or(|wanted| found.folder == wanted))
        .collect();

    if let (Some(wanted), true) = (name, mods.is_empty()) {
        return Err(Failure::new(format!(
            "no mod named '{wanted}' in {}; 'overbridge mods ls' lists them",
            dir.display()
        )));
    }
    let results: Vec<(&Mod, Result)> = mods
        .iter()
        .map(|found| (found, update_one(env, dir, found)))
        .collect();

    for (found, result) in &results {
        let detail = if result.detail.is_empty() {
            String::new()
        } else {
            format!(" ({})", result.detail)
        };

        out.push(format!(
            "{}: {}{detail}",
            found.folder,
            result.outcome.word()
        ));
    }
    let named = |wanted: &[Outcome]| -> Vec<String> {
        results
            .iter()
            .filter(|(_, result)| wanted.contains(&result.outcome))
            .map(|(found, _)| found.folder.clone())
            .collect()
    };

    if mods.is_empty() {
        out.push(format!("no mods installed in {}", dir.display()));
    } else {
        rewrite(
            dir,
            &Change {
                add: &named(&[Outcome::Updated, Outcome::Skipped]),
                drop: &named(&[Outcome::Failed]),
            },
        )?;
    }

    Ok(named(&[Outcome::Failed, Outcome::Kept]).len())
}
