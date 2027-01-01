//! The check before a removal: does the workspace hold work that would be lost.

use crate::hosted::SessionApi;
use crate::state::record_in;
use ob_prlist::Bots;
use ob_proto::state_view::StateError;
use std::cell::Cell;
use std::io::Write;
use std::path::Path;

use ob_cli::Env;
use ob_git::{Git, GitRead as _};
use ob_refresh::top_port::TopProviders;
use serde_json::Value;

use crate::rm_cache::{Record, claimed_cache, held_top, top_record};
use crate::rm_types::{Claim, RemoveError, failed, tree};

/// What the check reads: whose work, in which worktrees.
pub(crate) struct Site<'site> {
    pub(crate) env: &'site Env,
    pub(crate) ws: &'site str,
    pub(crate) claims: &'site [Claim],
}

/// The cache's merged PR heads, unless a claim moved since it was built (it then describes the old branch).
fn merged_heads(site: &Site<'_>, top: Option<&Record>) -> Option<Record> {
    let cache = claimed_cache(top?.clone(), site.claims);

    match cache.get("merged") {
        Some(Value::Object(heads)) => Some(heads.clone()),
        None
        | Some(
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_),
        ) => None,
    }
}

/// The head of the PR a review environment holds: its commits are that PR's, so they are no work of yours to lose.
pub(crate) fn review_head(meta: &Path, ws: &str) -> Option<String> {
    let state: Value = ob_fs::read_json(&meta.join("state.json")).ok().flatten()?;

    record_in(&state, ws)?
        .get("review")?
        .get("head")?
        .as_str()
        .map(str::to_owned)
}

/// Commits on no remote that the reviewed PR does not hold either. A fork's PR is on no remote ref.
pub(crate) fn unpushed(git: &Git, wt: &Path, review_head: Option<&str>) -> bool {
    git.has_unpushed(wt) && !review_head.is_some_and(|head| git.contained_in_pr_head(wt, head))
}

/// Nothing uncommitted or stashed, and each merged repo's HEAD is in its PR's head commit.
fn merged_clean(site: &Site<'_>, git: &Git, heads: &Record) -> bool {
    let review = review_head(&site.env.meta(), site.ws);

    for claim in site.claims {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        if !wt.exists() {
            continue;
        }

        if git.is_dirty(&wt) || git.has_stash(&wt, &[claim.branch.as_deref()]) {
            return false;
        }
        let clean = heads.get(&claim.repo).and_then(Value::as_str).map_or_else(
            || !unpushed(git, &wt, review.as_deref()),
            |head| git.contained_in_pr_head(&wt, head),
        );

        if !clean {
            return false;
        }
    }

    true
}

/// No repo holds uncommitted changes, unpushed commits or a stash.
pub(crate) fn git_clean(site: &Site<'_>, git: &Git) -> bool {
    let review = review_head(&site.env.meta(), site.ws);

    site.claims.iter().all(|claim| {
        let wt = tree(&site.env.root, site.ws, &claim.repo);

        !git.is_dirty(&wt)
            && !unpushed(git, &wt, review.as_deref())
            && !git.has_stash(&wt, &[claim.branch.as_deref()])
    })
}

/// Whether removing the workspace loses no work, with the cache read now.
pub(crate) fn no_unsaved_work(site: &Site<'_>, git: &Git, top: Option<&Record>) -> bool {
    merged_heads(site, top).map_or_else(
        || git_clean(site, git),
        |heads| merged_clean(site, git, &heads),
    )
}

pub(crate) fn work_list(obd: Option<&dyn SessionApi>) -> Option<Value> {
    let reply = obd?.call("GET", "/view/worklist/rows", None)?;

    serde_json::from_str(&reply.body)
        .ok()
        .filter(|_| reply.status == 200)
}

/// Re-read the PRs, since a stale cache hides a squash merge. An unreadable PR keeps the old cache and notes it on
/// `err`.
pub(crate) fn read_again(
    env: &Env,
    bots: Bots,
    ws: &str,
    tops: TopProviders,
    obd: Option<&dyn SessionApi>,
) -> Result<Option<Record>, StateError> {
    let unread = Cell::new(false);
    let found = ob_refresh::top_refresh::read_live(
        env,
        (bots, tops),
        &["--ws", ws],
        &|| work_list(obd),
        &|held| {
            let answer =
                obd.and_then(|api| api.call("GET", &format!("/view/top-data/{held}"), None));

            unread.set(
                !answer
                    .as_ref()
                    .is_some_and(|reply| matches!(reply.status, 200 | 404)),
            );

            answer
                .filter(|reply| reply.status == 200)
                .and_then(|reply| serde_json::from_str(&reply.body).ok())
        },
    )?;
    let Some(found) = found else {
        return Ok(None);
    };

    if !unread.get()
        && let (Some(api), Ok(body)) = (obd, serde_json::to_vec(&found.cache))
    {
        let path = format!("/refresh/top/{ws}/result");

        let _handed = api.call("POST", &path, Some(&body));
    }

    Ok(top_record(Some(found.cache)))
}

pub(crate) fn refresh(
    bots: Bots,
    site: &Site<'_>,
    tops: TopProviders,
    obd: Option<&dyn SessionApi>,
    err: &mut dyn Write,
) -> Option<Record> {
    let found = read_again(site.env, bots, site.ws, tops, obd).unwrap_or_else(|fault| {
        drop(writeln!(err, "overbridge: {fault}"));

        None
    });

    found.or_else(|| {
        drop(writeln!(
            err,
            "could not read the PRs of {} again. Using what was cached",
            site.ws
        ));

        held_top(obd, site.ws)
    })
}

/// `: <sha> <subject>; ...` of the commits past each merged PR head, or nothing.
fn named_leftovers(site: &Site<'_>, git: &Git, top: Option<&Record>) -> String {
    let Some(heads) = merged_heads(site, top) else {
        return String::new();
    };
    let names: Vec<String> = site
        .claims
        .iter()
        .filter_map(|claim| {
            let head = heads.get(&claim.repo).and_then(Value::as_str)?;

            git.leftover_commits(&tree(&site.env.root, site.ws, &claim.repo), head)
        })
        .flatten()
        .collect();

    if names.is_empty() {
        String::new()
    } else {
        format!(": {}", names.join("; "))
    }
}

/// Fail when removing the workspace would lose uncommitted, unpushed or unmerged work.
pub(crate) fn refuse_unsaved(
    bots: Bots,
    site: &Site<'_>,
    tops: TopProviders,
    obd: Option<&dyn SessionApi>,
    err: &mut dyn Write,
) -> Result<(), RemoveError> {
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

    if !no_unsaved_work(site, &git, held_top(obd, site.ws).as_ref()) {
        let again = refresh(bots, site, tops, obd, err);

        if !no_unsaved_work(site, &git, again.as_ref()) {
            return Err(failed(format!(
                "{} has unpushed or unmerged commits{} (use --force to discard)",
                site.ws,
                named_leftovers(site, &git, again.as_ref())
            )));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::error::Error;
    use std::path::Path;
    use std::process::Command;

    use ob_cli::Env;
    use ob_git::Git;
    use serde_json::json;

    use super::{Site, named_leftovers, unpushed};
    use crate::rm_types::Claim;

    fn git(wt: &Path, args: &[&str]) -> Result<String, Box<dyn Error>> {
        let out = Command::new("git")
            .arg("-C")
            .arg(wt)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .output()?;

        assert!(out.status.success(), "{args:?}");

        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    }

    #[test]
    fn a_reviewed_prs_own_commits_are_not_unsaved_work() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let wt = dir.path();
        git(wt, &["init", "--quiet"])?;
        git(wt, &["commit", "--quiet", "--allow-empty", "-m", "theirs"])?;
        let head = git(wt, &["rev-parse", "HEAD"])?;
        let plain = unpushed(&Git::default(), wt, None);
        let reviewed = unpushed(&Git::default(), wt, Some(&head));
        std::fs::write(wt.join("mine.txt"), "mine\n")?;
        git(wt, &["add", "mine.txt"])?;
        git(wt, &["commit", "--quiet", "-m", "mine"])?;
        let past_it = unpushed(&Git::default(), wt, Some(&head));

        assert_eq!((plain, reviewed, past_it), (true, false, true));

        Ok(())
    }

    #[test]
    fn a_refusal_names_the_commit_past_the_merged_head() -> Result<(), Box<dyn Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().to_path_buf();
        let wt = root.join("w1/app");
        std::fs::create_dir_all(&wt)?;
        git(&wt, &["init", "--quiet"])?;
        git(&wt, &["commit", "--quiet", "--allow-empty", "-m", "merged"])?;
        let head = git(&wt, &["rev-parse", "HEAD"])?;
        std::fs::write(wt.join("late.txt"), "late\n")?;
        git(&wt, &["add", "late.txt"])?;
        git(&wt, &["commit", "--quiet", "-m", "left behind"])?;
        let env = Env {
            root: root.clone(),
            cwd: root,
            name: None,
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        };
        let claims = [Claim {
            repo: "app".to_owned(),
            branch: None,
            pr: None,
        }];
        let site = Site {
            env: &env,
            ws: "w1",
            claims: &claims,
        };
        let top = json!({ "merged": { "app": head } });

        let named = named_leftovers(&site, &Git::default(), top.as_object());

        assert!(
            named.starts_with(": ") && named.ends_with(" left behind"),
            "{named}"
        );

        Ok(())
    }
}
