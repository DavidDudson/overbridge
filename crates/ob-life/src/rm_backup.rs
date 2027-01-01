//! `rm <ws> --backup <digest>`: pushes what exists only on this machine to backup branches, then removes the workspace.
//!
//! The digest is `GET /view/local/<ws>`'s, so what is pushed is what was seen. Nothing is removed unless every push is confirmed on the remote;
//! files are re-read once the agent is gone.

use std::path::Path;
use std::time::Duration;

use ob_cli::Env;
use ob_git::CliGit;
use ob_proc::tree::is_orchestration_tab;
use ob_ws::{
    LocalClaim, Snapshot, SystemLocalGit, digest, local_work, read_local_claims, snapshots,
};

use crate::rm::{RemoveIo, limits, listed_workspaces, millis, remove_guarded};
use crate::rm_types::{Guard, RemoveError, failed, orchestration_refusal};
use crate::state::held_phrase;

/// The marks of a workspace whose work is not its own to push.
const HELD: [(&str, &str); 3] = [
    ("admin", "an admin workspace"),
    ("review", "a review workspace"),
    ("iceboxed", "iceboxed"),
];

fn claims_of(env: &Env, ws: &str) -> Result<Vec<LocalClaim>, RemoveError> {
    read_local_claims(&env.meta(), ws)
        .map_err(|fault| failed(fault.to_string()))?
        .ok_or_else(|| failed(format!("no workspace '{ws}'")))
}

/// What `rm <ws> --local` prints: the list and the digest `--backup` takes, as JSON.
pub(crate) fn listed(env: &Env, ws: &str) -> Result<String, RemoveError> {
    let claims = claims_of(env, ws)?;
    let found = snapshots(&SystemLocalGit, &env.root.join(ws), &claims);

    serde_json::to_string(&local_work(ws, found)).map_err(|fault| failed(fault.to_string()))
}

/// Back up `ws` as listed under `seen`, then remove it.
pub(crate) fn remove_backed_up(
    env: &Env,
    ws: &str,
    seen: &str,
    io: &mut RemoveIo<'_>,
) -> Result<(), RemoveError> {
    refuse_held(env, ws)?;
    let limit = millis(limits(&env.root)?.git_timeout);
    let claims = claims_of(env, ws)?;
    let dir = env.root.join(ws);
    let found = snapshots(&SystemLocalGit, &dir, &claims);

    if digest(&found) != seen {
        return Err(failed(format!(
            "the files of {ws} changed since they were listed. Nothing was removed (read the list again)"
        )));
    }

    if let Some((repo, why)) = found
        .iter()
        .find_map(|one| Some((&one.work.repo, one.work.blocked.as_ref()?)))
    {
        return Err(failed(format!(
            "{ws}/{repo} cannot be backed up: {why}. Nothing was removed"
        )));
    }

    for line in push_all(ws, &dir, &found, limit)? {
        drop(writeln!(io.err, "backed up {line}"));
    }
    let unchanged = || {
        // the claims too: a repo added while the pushes ran has not been backed up
        let now = digest(&snapshots(&SystemLocalGit, &dir, &claims_of(env, ws)?));

        if now == seen {
            return Ok(());
        }

        Err(failed(format!(
            "the files of {ws} changed after the backup. Its worktrees are kept, but its agent was stopped (reopen it with: overbridge tab {ws})"
        )))
    };

    remove_guarded(env, ws, Guard::Backed(&unchanged), io)
}

fn refuse_held(env: &Env, ws: &str) -> Result<(), RemoveError> {
    if is_orchestration_tab(ws) {
        return Err(failed(orchestration_refusal(ws)));
    }
    let listed = listed_workspaces(env)?;
    let record = listed
        .get(ws)
        .ok_or_else(|| failed(format!("no workspace '{ws}'")))?;

    HELD.iter()
        .find(|(key, _)| record.get(key).is_some_and(|mark| !mark.is_null()))
        .map_or(Ok(()), |(key, what)| {
            let what = match (*key, record.as_object()) {
                ("iceboxed", Some(record)) => held_phrase(&env.meta(), record),
                _ => what,
            };

            Err(failed(format!("{ws} is {what}. Nothing was removed")))
        })
}

/// Push each repo that holds local-only work; one `repo: branch` line each.
fn push_all(
    ws: &str,
    dir: &Path,
    found: &[Snapshot],
    limit: Duration,
) -> Result<Vec<String>, RemoveError> {
    let mut pushed: Vec<String> = Vec::new();

    for one in found.iter().filter(|one| {
        let work = &one.work;

        !(work.commits.is_empty() && work.uncommitted.is_empty() && work.untracked.is_empty())
    }) {
        let repo = &one.work.repo;
        let branch = push_one(ws, &dir.join(repo), one, limit).map_err(|why| {
            let kept = if pushed.is_empty() {
                String::new()
            } else {
                format!(" (already pushed: {})", pushed.join(", "))
            };

            failed(format!(
                "backing up {ws}/{repo} failed: {why}. Nothing was removed{kept}"
            ))
        })?;
        pushed.push(format!("{repo}: {branch}"));
    }

    Ok(pushed)
}

/// Commit the listed tree on `HEAD`, leaving the branch and index alone, push it and see it on the remote.
fn push_one(ws: &str, wt: &Path, one: &Snapshot, limit: Duration) -> Result<String, String> {
    let git = CliGit::with_timeout(limit);
    let line = |args: &[&str]| {
        git.output(wt, args)
            .map(|text| text.trim().to_owned())
            .ok_or_else(|| format!("git {} failed", args.first().copied().unwrap_or_default()))
    };
    let (Some(head), Some(tree)) = (one.head.as_deref(), one.tree.as_deref()) else {
        return Err("git could not read the worktree".to_owned());
    };
    let sha = if line(&["rev-parse", &format!("{head}^{{tree}}")])? == tree {
        head.to_owned()
    } else {
        let message = format!("backup of {ws}");

        line(&["commit-tree", tree, "-p", head, "-m", &message])?
    };
    let branch = format!("backup/{ws}/{}", sha.get(..12).unwrap_or(&sha));
    ob_git::push_commit(wt, &sha, &branch, limit).map_err(|fault| fault.to_string())?;
    let remote = line(&["ls-remote", "origin", &format!("refs/heads/{branch}")])?;

    if remote.split_whitespace().next() != Some(sha.as_str()) {
        return Err(format!("{branch} is not on the remote after the push"));
    }

    Ok(branch)
}
