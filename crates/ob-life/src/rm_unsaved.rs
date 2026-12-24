//! The check before a removal: does the workspace hold work that would be lost (`refuseUnsavedWork` of `src/commands.ts`, and
//! `noUnsavedWork` of `src/top.ts`).

use std::io::Write;

use ob_cli::Env;
use ob_cli::refresh::Exit;
use ob_git::{Git, GitRead as _};
use serde_json::Value;

use crate::rm_cache::{Record, claimed_cache, read_top_cache};
use crate::rm_types::{Claim, RemoveError, failed, tree};

/// What the check reads: whose work, in which worktrees.
pub(crate) struct Site<'site> {
    pub(crate) env: &'site Env,
    pub(crate) ws: &'site str,
    pub(crate) claims: &'site [Claim],
}

/// The merged PR heads of the cache, unless a claim has moved since it was built (`claimedCache`): what it says of the old branch says
/// nothing of the new one.
fn merged_heads(site: &Site<'_>) -> Option<Record> {
    let cache = claimed_cache(read_top_cache(&site.env.meta(), site.ws), site.claims);

    match cache.get("merged") {
        Some(Value::Object(heads)) => Some(heads.clone()),
        None
        | Some(
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_),
        ) => None,
    }
}

/// `mergedClean`: nothing uncommitted or stashed, and each merged repo's HEAD is in its PR's head commit.
fn merged_clean(site: &Site<'_>, git: &Git, heads: &Record) -> bool {
    for claim in site.claims {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        if !wt.exists() {
            continue;
        }

        if git.is_dirty(&wt) || git.has_stash(&wt, &[claim.branch.as_deref()]) {
            return false;
        }
        let clean = heads.get(&claim.repo).and_then(Value::as_str).map_or_else(
            || !git.has_unpushed(&wt),
            |head| git.contained_in_pr_head(&wt, head),
        );

        if !clean {
            return false;
        }
    }

    true
}

/// `gitClean`: no repo holds uncommitted changes, unpushed commits or a stash.
pub(crate) fn git_clean(site: &Site<'_>, git: &Git) -> bool {
    site.claims.iter().all(|claim| {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        !git.is_dirty(&wt)
            && !git.has_unpushed(&wt)
            && !git.has_stash(&wt, &[claim.branch.as_deref()])
    })
}

/// `noUnsavedWork`, with the cache read now.
pub(crate) fn no_unsaved_work(site: &Site<'_>, git: &Git) -> bool {
    merged_heads(site).map_or_else(
        || git_clean(site, git),
        |heads| merged_clean(site, git, &heads),
    )
}

/// Read the PRs again, as `refreshTop` does: a stale cache hides a squash merge. One that cannot be read leaves the old cache, as a flaky
/// network does for TypeScript, and says so on `err`.
pub(crate) fn refresh(site: &Site<'_>, err: &mut dyn Write) {
    match ob_cli::top_refresh::run(
        site.env,
        &ob_cli::GitCli,
        &["--ws", site.ws],
        &mut |_line| {},
    ) {
        Exit::Code(0) => {}
        Exit::Code(_) | Exit::Fallback => {
            drop(writeln!(
                err,
                "could not read the pull requests of {} again. Using what was cached",
                site.ws
            ));
        }
    }
}

/// Fail when removing the workspace would lose uncommitted, unpushed or unmerged work.
pub(crate) fn refuse_unsaved(site: &Site<'_>, err: &mut dyn Write) -> Result<(), RemoveError> {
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

    if !no_unsaved_work(site, &git) {
        refresh(site, err);

        if !no_unsaved_work(site, &git) {
            return Err(failed(format!(
                "{} has unpushed or unmerged commits (use --force to discard)",
                site.ws
            )));
        }
    }

    Ok(())
}
