//! `mods update`: fast-forward each git mod and check it again.

use std::fs;

use crate::deps::Deps;
use crate::fail::{Fail, Res};
use crate::install::check_mod;
use crate::model::{Mod, Source, list_mods, write_marketplace};

/// The outcome of updating one mod. `Kept` failed but stays on the version that passed; `Failed` no longer loads.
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

struct Result {
    outcome: Outcome,
    detail: String,
}

fn verdict(outcome: Outcome, detail: impl Into<String>) -> Result {
    Result {
        outcome,
        detail: detail.into(),
    }
}

/// Check a mod that has no git history to pull, so the marketplace can list it.
fn recheck(deps: &Deps<'_>, found: &Mod) -> Result {
    let why = if found.source == Source::Link {
        let target = fs::read_link(&found.dir).unwrap_or_default();

        format!("linked to {}. Edit it there", target.display())
    } else {
        "not a git checkout".to_owned()
    };

    match check_mod(deps, &found.dir, &found.folder) {
        None => verdict(Outcome::Skipped, why),
        Some(problem) => verdict(Outcome::Failed, format!("{why}, and {problem}")),
    }
}

/// Put a pulled mod that fails its checks back on the commit that passed.
fn roll_back(deps: &Deps<'_>, found: &Mod, before: &str, problem: &str) -> Result {
    let head = before.trim();
    let after = deps.run(&["git", "rev-parse", "HEAD"], Some(&found.dir));

    if head.is_empty() || head == after.stdout.trim() {
        return verdict(Outcome::Failed, format!("{problem}; it no longer loads"));
    }
    // --keep moves HEAD back but keeps local edits to the clone, and refuses when they would conflict
    let reset = deps.run(&["git", "reset", "--keep", head], Some(&found.dir));

    if reset.ok {
        verdict(
            Outcome::Kept,
            format!(
                "pulled, but {problem}. overbridge reset it to {head}, the last commit that passed"
            ),
        )
    } else {
        verdict(
            Outcome::Failed,
            format!("pulled, but {problem}. overbridge could not reset it, so it no longer loads"),
        )
    }
}

/// Pull a git mod and check it again.
fn update_one(deps: &Deps<'_>, found: &Mod) -> Result {
    if found.source != Source::Git {
        return recheck(deps, found);
    }
    let before = deps.run(&["git", "rev-parse", "HEAD"], Some(&found.dir));
    let pull = deps.run(&["git", "pull", "--ff-only"], Some(&found.dir));

    if !pull.ok {
        return verdict(
            Outcome::Kept,
            format!(
                "git pull --ff-only failed, so it stays on the commit that passed: {}",
                pull.combined()
            ),
        );
    }

    match check_mod(deps, &found.dir, &found.folder) {
        None => verdict(
            Outcome::Updated,
            pull.stdout.trim().lines().last().unwrap_or_default(),
        ),
        Some(problem) if before.ok => roll_back(deps, found, &before.stdout, &problem),
        Some(problem) => verdict(Outcome::Failed, format!("{problem}; it no longer loads")),
    }
}

/// `mods update [name]`: the number of mods that failed or were kept back.
pub(crate) fn update(deps: &Deps<'_>, name: Option<&str>) -> Res<usize> {
    let mods: Vec<Mod> = list_mods(deps.dir)
        .into_iter()
        .filter(|found| name.is_none_or(|only| found.folder == only))
        .collect();

    if let Some(only) = name.filter(|_| mods.is_empty()) {
        return Err(Fail::new(format!(
            "no mod named '{only}' in {}; 'overbridge mods ls' lists them",
            deps.dir.display()
        )));
    }
    let results: Vec<(&Mod, Result)> = mods
        .iter()
        .map(|found| (found, update_one(deps, found)))
        .collect();

    for (found, result) in &results {
        let detail = if result.detail.is_empty() {
            String::new()
        } else {
            format!(" ({})", result.detail)
        };

        deps.say(&format!(
            "{}: {}{detail}",
            found.folder,
            result.outcome.word()
        ));
    }
    let folders = |wanted: &[Outcome]| -> Vec<String> {
        results
            .iter()
            .filter(|(_, result)| wanted.contains(&result.outcome))
            .map(|(found, _)| found.folder.clone())
            .collect()
    };

    if mods.is_empty() {
        deps.say(&format!("no mods installed in {}", deps.dir.display()));
    } else {
        write_marketplace(
            deps.dir,
            &folders(&[Outcome::Updated, Outcome::Skipped]),
            &folders(&[Outcome::Failed]),
        )?;
    }

    Ok(folders(&[Outcome::Failed, Outcome::Kept]).len())
}
