//! `overbridge restart <name> --at <ms>`: the user starts a finished workspace again, under its own name, on the
//! branches it held, with its conversation resumed. An agent never runs it.

use std::path::Path;

use ob_fs::outcome::{EndClaim, Outcome, Restart};
use ob_view::restart::{has_conversation, merged, projects_dir, refusal, with_merged};
use ob_ws::LaunchRole;
use serde_json::Value;

use crate::add::add_repo;
use crate::args::parse_strict_short;
use crate::checkout::{Options, checkout};
use crate::new::{Origin, create_workspace};
use crate::pr_record::asked;
use crate::rm::remove_workspace;
use crate::state::{with_state, workspace};
use crate::watch_deliver::open_or_fail;
use crate::{Ctx, Failure, RemoveError, RemoveIo, SessionApi};

const USAGE: &str =
    "usage: overbridge restart <name> --at <ms> (run it yourself, outside any agent)";
const GIT_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// The record of `ws`, when it is still the ending the user saw.
fn record_at(meta: &Path, ws: &str, at: u64) -> Result<Outcome, Failure> {
    let record = ob_fs::outcome::read(meta, ws)
        .map_err(|fault| Failure::say(fault.to_string()))?
        .ok_or_else(|| Failure::say(format!("no finished workspace '{ws}'")))?;

    match record.end.as_ref() {
        Some(end) if end.at == at => Ok(record),
        _ => Err(Failure::say(format!(
            "{ws} ended again since; look at it first"
        ))),
    }
}

/// The first of `<branch>-2`, `-3`… that no record and no ref holds.
fn next_branch(branch: &str, taken: impl Fn(&str) -> bool) -> String {
    (2..u32::MAX)
        .map(|number| format!("{branch}-{number}"))
        .find(|candidate| !taken(candidate))
        .unwrap_or_else(|| branch.to_owned())
}

fn resolves(tree: &Path, full: &str) -> bool {
    ob_git::git_text(tree, &["rev-parse", "-q", "--verify", full], GIT_LIMIT).is_some()
}

fn has_ref(tree: &Path, name: &str) -> bool {
    ["refs/heads", "refs/remotes/origin"]
        .iter()
        .any(|space| resolves(tree, &format!("{space}/{name}")))
}

/// The record with every pull request that merged since the removal marked so.
fn with_merges(ctx: &Ctx<'_>, record: Outcome, claims: &[EndClaim]) -> Result<Outcome, Failure> {
    claims.iter().try_fold(record, |record, claim| {
        let (Some(branch), Some(pr)) = (claim.branch.as_deref(), claim.pr) else {
            return Ok(record);
        };

        if merged(&record, claim) {
            return Ok(record);
        }
        let number = pr.to_string();
        let tree = ctx
            .env
            .root
            .join(".bare")
            .join(format!("{}.git", claim.repo));
        let state = asked(ctx.var, &tree, &["pr", "view", &number, "--json", "state"])
            .map_err(|fault| Failure::say(format!("cannot read pull request #{pr}: {fault}")))?;
        let done = serde_json::from_str::<Value>(&state)
            .is_ok_and(|found| found.get("state") == Some(&Value::from("MERGED")));

        if done {
            return Ok(with_merged(record, &claim.repo, branch));
        }

        Ok(record)
    })
}

/// Put one repo of the ended workspace back on its branch; the claim is refused as any checkout's is.
fn restore(ctx: &mut Ctx<'_>, ws: &str, record: &Outcome, claim: &EndClaim) -> Result<(), Failure> {
    let repo = claim.repo.as_str();

    add_repo(ctx, repo, Some(ws))?;
    let Some(branch) = claim.branch.as_deref() else {
        return Ok(());
    };
    // the add fetches, so the checkout does not
    let plain = Options {
        fetch: false,
        ..Options::plain()
    };

    let tree = ctx.env.root.join(ws).join(repo);
    // a checkout reads a base only as `origin/<branch>`
    let base = claim
        .base
        .as_deref()
        .map(|base| base.strip_prefix("origin/").unwrap_or(base))
        // a base deleted since leaves the default branch
        .filter(|base| resolves(&tree, &format!("refs/remotes/origin/{base}")))
        .map(|base| format!("origin/{base}"));
    let options = Options {
        base: base.as_deref(),
        ..plain
    };

    if !merged(record, claim) {
        // with no ref left, a checkout would cut an empty branch and give it the old pull request
        if claim.pr.is_some() && !has_ref(&tree, branch) {
            return Err(Failure::say(format!(
                "cannot start {ws} again: branch {branch} of {repo} is gone from this machine and origin"
            )));
        }

        return checkout(ctx, (ws, repo), branch, &options);
    }
    let next = next_branch(branch, |name| {
        record.layers.contains_key(&format!("{repo}@{name}")) || has_ref(&tree, name)
    });

    checkout(ctx, (ws, repo), &next, &options)
}

/// Fill the workspace just created from what its ending recorded.
fn refill(ctx: &mut Ctx<'_>, ws: &str, record: &Outcome, held: &Restart) -> Result<(), Failure> {
    for claim in &held.claims {
        restore(ctx, ws, record, claim)?;
    }

    with_state(ctx, |_ctx, state| {
        let entry = workspace(state, ws)?;

        // a merged PR stays behind: the work goes on from a new branch
        for claim in held.claims.iter().filter(|claim| !merged(record, claim)) {
            let repo = entry
                .get_mut("repos")
                .and_then(|repos| repos.get_mut(&claim.repo))
                .and_then(Value::as_object_mut);

            if let (Some(repo), Some(pr)) = (repo, claim.pr) {
                repo.insert("pr".to_owned(), Value::from(pr));
            }
        }

        if held.local_dir {
            entry.insert("localDir".to_owned(), Value::Bool(true));
        }

        if let Some(launch) = &held.launch {
            entry.insert("launch".to_owned(), launch.clone());
        }

        if let Some(topic) = &held.topic {
            entry.insert("topic".to_owned(), Value::String(topic.clone()));
        }

        Ok(())
    })?;

    crate::add::scaffold(ctx, ws)
}

pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    if crate::admin::under_agent(ctx) {
        return Err(Failure::say(USAGE));
    }
    let parsed = parse_strict_short(words, &[("at", None)], &[])?;
    let (Some(ws), Some(at)) = (
        parsed.positionals.first().map(String::as_str),
        parsed.value("at").and_then(|at| at.parse::<u64>().ok()),
    ) else {
        return Err(Failure::say(USAGE));
    };
    let record = record_at(&ctx.env.meta(), ws, at)?;
    let held = record.end.as_ref().and_then(|end| end.restart.clone());
    let conversation = projects_dir(ctx.var).map(|projects| {
        let claims = held.as_ref().map_or(&[][..], |held| held.claims.as_slice());

        has_conversation(&projects, &ctx.env.root, ws, claims)
    });

    if let Some(why) = refusal(&record, conversation) {
        return Err(Failure::say(format!("cannot start {ws} again: {why}")));
    }
    let Some(held) = held else {
        return Err(Failure::say(USAGE));
    };

    let record = with_merges(ctx, record, &held.claims)?;

    create_workspace(ctx, ws, &[], held.agent.as_deref(), Origin::Revive)?;

    if let Err(fault) = refill(ctx, ws, &record, &held) {
        let mut io = RemoveIo {
            bots: ctx.bots,
            err: &mut *ctx.err,
            var: ctx.var,
            obd: ctx.obd.map(|api| -> &dyn SessionApi { api }),
            tops: ctx.tops,
        };

        // the claim's or checkout's own failure is the one to report
        match remove_workspace(ctx.env, ws, true, &mut io) {
            Ok(()) | Err(RemoveError::Failed(_)) => {}
        }

        return Err(fault);
    }
    open_or_fail(ctx, ws, (LaunchRole::Implementer, true), None)?;
    drop(writeln!(ctx.out, "{ws}"));

    Ok(())
}
