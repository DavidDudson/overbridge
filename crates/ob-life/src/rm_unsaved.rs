//! The check before a removal: does the workspace hold work that would be lost (`refuseUnsavedWork` of `src/commands.ts`, and
//! `noUnsavedWork` of `src/top.ts`).

use std::path::Path;

use ob_cli::Env;
use ob_cli::refresh::Exit;
use ob_git::{Git, GitRead as _};
use serde_json::{Map, Value};

use crate::rm_types::{Claim, RemoveError, failed, tree};

type Record = Map<String, Value>;

/// What the check reads: whose work, in which worktrees.
pub(crate) struct Site<'site> {
    pub(crate) env: &'site Env,
    pub(crate) ws: &'site str,
    pub(crate) claims: &'site [Claim],
}

/// The top cache of `ws`: empty when there is none; a file that is not an object is TypeScript's to judge.
fn read_cache(meta: &Path, ws: &str) -> Result<Record, RemoveError> {
    let text = match std::fs::read_to_string(meta.join("top").join(format!("{ws}.json"))) {
        Ok(text) => text,
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => return Ok(Record::new()),
        Err(_unreadable) => return Err(RemoveError::NeedsTypeScript),
    };

    let Ok(Value::Object(cache)) = serde_json::from_str::<Value>(&text) else {
        return Err(RemoveError::NeedsTypeScript);
    };

    Ok(cache)
}

/// Whether JavaScript reads `value` as true, for the kinds a cache field holds.
const fn truthy(value: Option<&Value>) -> Result<bool, RemoveError> {
    match value {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(Value::Object(_)) => Ok(true),
        Some(Value::Number(_) | Value::String(_) | Value::Array(_)) => {
            Err(RemoveError::NeedsTypeScript)
        }
    }
}

/// The merged PR heads of the cache, unless a claim has moved since it was built (`claimedCache`): what it says of the old branch says
/// nothing of the new one.
fn merged_heads(site: &Site<'_>) -> Result<Option<Record>, RemoveError> {
    let mut cache = read_cache(&site.env.meta(), site.ws)?;

    if !truthy(cache.get("merged"))? {
        return Ok(None);
    }
    let branches = cache.get("branches").and_then(Value::as_object);
    let moved = site.claims.iter().any(|claim| {
        claim.branch.as_deref().is_some_and(|branch| {
            branches
                .and_then(|built| built.get(&claim.repo))
                .and_then(Value::as_str)
                != Some(branch)
        })
    });

    if moved {
        return Ok(None);
    }

    if let Some(Value::Object(heads)) = cache.remove("merged") {
        Ok(Some(heads))
    } else {
        Err(RemoveError::NeedsTypeScript)
    }
}

/// `mergedClean`: nothing uncommitted or stashed, and each merged repo's HEAD is in its PR's head commit.
fn merged_clean(site: &Site<'_>, git: &Git, heads: &Record) -> Result<bool, RemoveError> {
    for claim in site.claims {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        if !wt.exists() {
            continue;
        }

        if git.is_dirty(&wt) || git.has_stash(&wt, &[claim.branch.as_deref()]) {
            return Ok(false);
        }
        let clean = match heads.get(&claim.repo) {
            None => !git.has_unpushed(&wt),
            Some(Value::String(head)) => git.contained_in_pr_head(&wt, head),
            Some(
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::Array(_)
                | Value::Object(_),
            ) => {
                return Err(RemoveError::NeedsTypeScript);
            }
        };

        if !clean {
            return Ok(false);
        }
    }

    Ok(true)
}

/// `gitClean`: no repo holds uncommitted changes, unpushed commits or a stash.
fn git_clean(site: &Site<'_>, git: &Git) -> bool {
    site.claims.iter().all(|claim| {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        !git.is_dirty(&wt)
            && !git.has_unpushed(&wt)
            && !git.has_stash(&wt, &[claim.branch.as_deref()])
    })
}

/// `noUnsavedWork`, with the cache read now.
fn no_unsaved_work(site: &Site<'_>, git: &Git) -> Result<bool, RemoveError> {
    merged_heads(site)?.map_or_else(
        || Ok(git_clean(site, git)),
        |heads| merged_clean(site, git, &heads),
    )
}

/// Read the PRs again, as `refreshTop` does: a stale cache hides a squash merge.
fn refresh(site: &Site<'_>) -> Result<(), RemoveError> {
    match ob_cli::top_refresh::run(
        site.env,
        &ob_cli::GitCli,
        &["--ws", site.ws],
        &mut |_line| {},
    ) {
        Exit::Code(0) => Ok(()),
        Exit::Code(_) | Exit::Fallback => Err(RemoveError::NeedsTypeScript),
    }
}

/// Fail when removing the workspace would lose uncommitted, unpushed or unmerged work.
pub(crate) fn refuse_unsaved(site: &Site<'_>) -> Result<(), RemoveError> {
    let git = Git::default();
    let dirty: Vec<&str> = site
        .claims
        .iter()
        .filter(|claim| git.is_dirty(&tree(&site.env.root, site.ws, &claim.repo)))
        .map(|claim| claim.repo.as_str())
        .collect();

    if !dirty.is_empty() {
        return Err(failed(format!(
            "{} has uncommitted changes in: {} (use --force to discard)",
            site.ws,
            dirty.join(", ")
        )));
    }

    if !no_unsaved_work(site, &git)? {
        refresh(site)?;

        if !no_unsaved_work(site, &git)? {
            return Err(failed(format!(
                "{} has unpushed or unmerged commits (use --force to discard)",
                site.ws
            )));
        }
    }

    Ok(())
}
