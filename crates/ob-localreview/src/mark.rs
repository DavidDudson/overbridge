//! The local-review mark on a workspace record in `state.json`.

use std::path::PathBuf;

use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use ob_git::GitRead;
use ob_proto::state_view::{self, Claim, Record, StateError, Workspaces};
use serde_json::{Map, Value, json};

use crate::Env;
use crate::failure::Failure;
use crate::listed::{Probe, Unlisted, review_row};
use crate::rules::{RiskRequest, js_trim, parse_risk, summary_problem};

/// A record or a mark as written, to change in place.
type Fields = Map<String, Value>;

const ICEBOX_LOCAL_REVIEW: &str = "local review";
const ICEBOX_FROZEN: &str = "frozen";

fn state_file(env: &Env<'_>) -> PathBuf {
    env.meta.join("state.json")
}

fn worktree(env: &Env<'_>, name: &str, repo: &str) -> PathBuf {
    env.root.join(name).join(repo)
}

fn no_workspace(name: &str) -> Failure {
    Failure(format!("no workspace '{name}'"))
}

fn damaged(fault: &StateError) -> Failure {
    Failure(fault.to_string())
}

/// Read without the lock; none without a `state.json`.
fn read_state(env: &Env<'_>) -> Result<Option<Value>, Failure> {
    state_view::read(std::fs::read_to_string(state_file(env))).map_err(|fault| damaged(&fault))
}

fn record_of<'state>(state: &'state Value, name: &str) -> Result<Record<'state>, Failure> {
    let record = Workspaces::of(state)
        .and_then(|all| all.record(name))
        .map_err(|fault| damaged(&fault))?
        .ok_or_else(|| no_workspace(name))?;
    record.check().map_err(|fault| damaged(&fault))?;

    Ok(record)
}

fn claims_of(record: Record<'_>) -> Result<Vec<Claim<'_>>, Failure> {
    record.claims().map_err(|fault| damaged(&fault))
}

fn claims_pr(claim: Claim<'_>) -> Result<bool, Failure> {
    Ok(claim.pr().map_err(|fault| damaged(&fault))?.is_some())
}

/// `--ws`, else the bound one; it must be in `state.json`.
pub(crate) fn require_ws(env: &Env<'_>, explicit: Option<&str>) -> Result<String, Failure> {
    let name = explicit
        .or(env.name)
        .ok_or("not inside a workspace. cd into one or pass --ws <name>")?;

    let state = read_state(env)?.ok_or_else(|| no_workspace(name))?;
    record_of(&state, name)?;

    Ok(name.to_owned())
}

fn repos_of(record: Record<'_>) -> Result<Vec<String>, Failure> {
    Ok(claims_of(record)?
        .into_iter()
        .map(|claim| claim.repo().to_owned())
        .collect())
}

fn has_pr(record: Record<'_>) -> Result<bool, Failure> {
    claims_of(record)?
        .into_iter()
        .try_fold(false, |found, claim| Ok(found || claims_pr(claim)?))
}

/// True while each repo the mark names is at the recorded commit and has no PR.
fn awaits_review(env: &Env<'_>, git: &impl GitRead, record: Record<'_>) -> Result<bool, Failure> {
    let name = record.name();
    let Some(heads) = record
        .fields()
        .get("localReview")
        .and_then(|mark| mark.get("heads"))
        .and_then(Value::as_object)
    else {
        return Ok(false);
    };
    let claims = claims_of(record)?;

    heads
        .iter()
        .try_fold(!heads.is_empty(), |awaits, (repo, sha)| {
            if !awaits {
                return Ok(false);
            }
            let claim = claims.iter().find(|claim| claim.repo() == repo);
            let unshipped = claim
                .map(|claim| claims_pr(*claim))
                .transpose()?
                .is_some_and(|has_pr| !has_pr);

            Ok(unshipped
                && git
                    .head_sha(&worktree(env, name, repo))
                    .is_some_and(|found| sha.as_str() == Some(found.as_str())))
        })
}

fn heads_of(env: &Env<'_>, git: &impl GitRead, record: Record<'_>) -> Result<Fields, Failure> {
    let name = record.name();
    let heads: Fields = repos_of(record)?
        .into_iter()
        .filter_map(|repo| {
            let sha = git.head_sha(&worktree(env, name, &repo))?;

            Some((repo, Value::String(sha)))
        })
        .collect();

    if heads.is_empty() {
        return Err(Failure(format!("{name} has no readable worktree to mark")));
    }

    Ok(heads)
}

/// Under the `state.json` lock; nothing is written when `change` fails.
fn with_state<Out>(
    env: &Env<'_>,
    change: impl FnOnce(&mut Value) -> Result<Out, Failure>,
) -> Result<Out, Failure> {
    let done = update_json(
        &state_file(env),
        (&env.meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        change,
    );

    match done {
        Ok(out) => Ok(out),
        Err(UpdateError::Aborted(failure)) => Err(failure),
        Err(UpdateError::Fs(fault)) => Err(Failure(fault.to_string())),
    }
}

fn record_mut<'state>(state: &'state mut Value, name: &str) -> Result<&'state mut Fields, Failure> {
    state
        .get_mut("workspaces")
        .and_then(Value::as_object_mut)
        .and_then(|all| all.get_mut(name))
        .and_then(Value::as_object_mut)
        .ok_or_else(|| no_workspace(name))
}

/// Returns the line to print.
pub(crate) fn ready(
    env: &Env<'_>,
    git: &impl GitRead,
    explicit: Option<&str>,
    summary: Option<&str>,
) -> Result<String, Failure> {
    if let Some(problem) = summary_problem(summary) {
        return Err(problem.into());
    }
    let name = require_ws(env, explicit)?;
    let state = read_state(env)?.ok_or_else(|| no_workspace(&name))?;
    let current = record_of(&state, &name)?;

    if !ob_config::needs_local_review(env.root, Some(&name), repos_of(current)?, env.vocabulary) {
        return Err(Failure(format!(
            "{name} needs no local review. Commit the work and ship it with the ship-pr skill."
        )));
    }
    let dirty: Vec<String> = repos_of(current)?
        .into_iter()
        .filter(|repo| git.is_dirty(&worktree(env, &name, repo)))
        .collect();

    if !dirty.is_empty() {
        return Err(Failure(format!(
            "{name} has uncommitted changes in {}. Commit them, then mark the work for local review.",
            dirty.join(", ")
        )));
    }

    if has_pr(current)? {
        return Err(Failure(format!(
            "{name} already has a PR. Local review is for unshipped work. Push to the PR."
        )));
    }
    let text = js_trim(summary.unwrap_or_default()).to_owned();

    with_state(env, |state| {
        let heads = heads_of(env, git, record_of(state, &name)?)?;
        let record = record_mut(state, &name)?;
        let kept = record
            .get("localReview")
            .filter(|mark| mark.get("heads").and_then(Value::as_object) == Some(&heads))
            .and_then(|mark| mark.get("risks"))
            .filter(|risks| risks.as_array().is_some_and(|list| !list.is_empty()))
            .cloned();
        let mut mark = Map::new();
        mark.insert("summary".to_owned(), json!(text));
        mark.insert("at".to_owned(), json!(ob_time::iso_text(env.now_ms)));
        mark.insert("heads".to_owned(), Value::Object(heads));

        if let Some(risks) = kept {
            mark.insert("risks".to_owned(), risks);
        }
        record.insert("localReview".to_owned(), Value::Object(mark));

        Ok(())
    })?;

    Ok(unlisted(env, git, &name)?.map_or_else(
        || format!(
            "{name} is awaiting local review. Mark its riskiest chunks with local_review_risk, then end your turn. The user reviews it from the sidebar. A commit or PR clears the mark."
        ),
        |reason| format!(
            "{name} is marked for local review, but the Local review tab does not list it: {reason}."
        ),
    ))
}

/// Why the Local review tab leaves `name` out, or `None` when it lists it.
fn unlisted(env: &Env<'_>, git: &impl GitRead, name: &str) -> Result<Option<Unlisted>, Failure> {
    let state = read_state(env)?.ok_or_else(|| no_workspace(name))?;
    let record = record_of(&state, name)?;
    let probe = Probe {
        now_ms: env.now_ms,
        alive: &env.alive,
        head_of: &|ws, repo| git.head_sha(&worktree(env, ws, repo)),
        items_of: &|armada| ob_fs::armada_items(env.meta, armada),
    };

    Ok(review_row(&state, record, probe).err())
}

/// Returns the line to print.
pub(crate) fn status(
    env: &Env<'_>,
    git: &impl GitRead,
    explicit: Option<&str>,
) -> Result<String, Failure> {
    let name = require_ws(env, explicit)?;

    Ok(unlisted(env, git, &name)?.map_or_else(
        || format!("{name} is listed in the Local review tab."),
        |reason| format!("{name} is not listed in the Local review tab: {reason}."),
    ))
}

/// Returns the line to print.
pub(crate) fn risk(
    env: &Env<'_>,
    git: &impl GitRead,
    explicit: Option<&str>,
    request: &RiskRequest<'_>,
) -> Result<String, Failure> {
    let name = require_ws(env, explicit)?;

    let added = with_state(env, |state| {
        let view = record_of(state, &name)?;

        if !view.has("localReview") || !awaits_review(env, git, view)? {
            return Err(Failure(format!(
                "{name} is not awaiting local review (no mark, or a commit or PR cleared it). Run local-review ready, then mark its risky chunks."
            )));
        }
        let existing = view
            .fields()
            .get("localReview")
            .and_then(|mark| mark.get("risks"))
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        let parsed = parse_risk(request, &repos_of(view)?, existing)?;
        let record = record_mut(state, &name)?;
        let Some(Value::Object(mark)) = record.get_mut("localReview") else {
            return Err(no_workspace(&name));
        };

        if let Some(Value::Array(list)) = mark.get_mut("risks") {
            list.push(parsed.clone());
        } else {
            mark.insert("risks".to_owned(), json!([&parsed]));
        }

        Ok(parsed)
    })?;
    let shown = |key: &str| {
        added
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let lines = added
        .get("lines")
        .and_then(Value::as_array)
        .map_or_default(|pair| {
            let part = |at: usize| pair.get(at).and_then(Value::as_u64).unwrap_or_default();

            format!(":{}-{}", part(0), part(1))
        });

    Ok(format!(
        "{name}: marked {}/{}{lines} as risky for the local review",
        shown("repo"),
        shown("file")
    ))
}

/// Returns the line to print.
/// `since` is the time on the row the person dropped; another one means the mark changed since.
pub(crate) fn clear(
    env: &Env<'_>,
    explicit: Option<&str>,
    since: Option<&str>,
) -> Result<String, Failure> {
    let name = require_ws(env, explicit)?;

    with_state(env, |state| {
        let record = record_mut(state, &name)?;
        let shown = record.get("iceboxed").map_or_else(
            || record.get("localReview").and_then(|mark| mark.get("at")),
            |icebox| icebox.get("since"),
        );

        if since.is_some_and(|since| shown.and_then(Value::as_str) != Some(since)) {
            return Err(format!("{name} has a newer mark: read the list again").into());
        }
        record.shift_remove("localReview");

        if let Some(Value::Object(icebox)) = record.get_mut("iceboxed")
            && icebox.get("reason").and_then(Value::as_str) == Some(ICEBOX_LOCAL_REVIEW)
        {
            icebox.insert("reason".to_owned(), json!(ICEBOX_FROZEN));
        }

        Ok(())
    })?;

    Ok(format!("{name} is no longer awaiting local review"))
}
