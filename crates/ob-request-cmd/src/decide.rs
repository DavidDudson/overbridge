//! `overbridge request deny <id>` and `approve <id> [--workspace]`: the user reads the whole request, confirms at a terminal, and the request is
//! marked denied, or run exactly as shown (`decideCommand` in `src/request-cmd.ts`).

use serde_json::json;

use crate::history::{self, Event};
use crate::outcome::outcome_reply;
use crate::reply::{Facts, Reply, USER_USAGE, reply, reply_owned};
use crate::run::{self, Decision};
use crate::store::{Record, Status, StoreError, audit, find_by_prefix, read_request, transition};
use crate::view::{describe_request, short_id};

/// Why a request could not be denied.
#[derive(Debug, thiserror::Error)]
pub(crate) enum DenyError {
    #[error("no such request (or it changed since it was shown)")]
    Changed,
    #[error("the request is {0}")]
    Settled(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// The request now denied, or why it can no longer be.
fn deny_record(found: &Record, facts: &Facts<'_>, now: i64) -> Result<Record, DenyError> {
    let current = read_request(facts.meta, &found.id)
        .filter(|record| record.digest == found.digest)
        .ok_or(DenyError::Changed)?;
    let patch = [
        ("status", json!(Status::Denied.name())),
        ("decidedAt", json!(now)),
    ];
    let next = transition(
        facts.meta,
        &found.id,
        &[Status::Pending, Status::Manual],
        &patch,
        now,
    )?;

    next.ok_or_else(|| DenyError::Settled(current.status_at(now).name()))
}

/// The request the user named and confirmed, with whether they asked for a standing grant; or the reply that ends the command. The flags are
/// those `show` takes: only `--workspace` is accepted. `ending` is the question's last line, given whether the grant was asked for.
fn confirmed(
    args: &[String],
    facts: &Facts<'_>,
    now: i64,
    ending: &dyn Fn(bool) -> &'static str,
) -> Result<(Record, bool), Reply> {
    let Some((id, flags)) = args.split_first().filter(|(id, _)| !id.is_empty()) else {
        return Err(reply(1, &[USER_USAGE]));
    };

    if flags.iter().any(|flag| flag != "--workspace") {
        return Err(reply(1, &[USER_USAGE]));
    }
    let found = find_by_prefix(facts.meta, id)
        .map_err(|problem| reply_owned(1, &[format!("overbridge request: {problem}")]))?;

    let Some(confirm) = facts.confirm else {
        return Err(reply(
            1,
            &["overbridge request: approving and denying need a terminal: run it in a terminal"],
        ));
    };
    let workspace = !flags.is_empty();
    let mut question = describe_request(&found, now);

    question.push(String::new());
    question.push(ending(workspace).to_owned());

    if !confirm(&question.join("\n")) {
        return Err(reply(1, &["not confirmed: nothing changed"]));
    }

    Ok((found, workspace))
}

/// `approve`: run the request as shown, once, or again for the workspace while no outside text is in play.
pub(crate) fn approve(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let ending = |workspace: bool| {
        if workspace {
            "Run this exactly as shown, and again for this workspace while no outside text is in play? [y/N] "
        } else {
            "Run this exactly as shown? [y/N] "
        }
    };
    let (found, workspace) = match confirmed(args, facts, now, &ending) {
        Ok(chosen) => chosen,
        Err(refusal) => return refusal,
    };
    let scope = if workspace {
        Decision::Workspace
    } else {
        Decision::Once
    };

    approved(&found.id, scope, &found.digest, facts)
}

fn approved(id: &str, scope: Decision, digest: &str, facts: &Facts<'_>) -> Reply {
    match run::approve(id, scope, digest, facts.runner, facts.now) {
        Ok(ran) => outcome_reply(&ran, (facts.now)()),
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}

/// `approve-shown <id> <digest> [--workspace]`: the daemon's half of an approval a person confirmed in a frontend. The digest binds it to what they
/// read, so a request that changed since runs nothing. Refused under an agent like `approve`; the confirmation is the frontend's.
pub(crate) fn approve_shown(args: &[String], facts: &Facts<'_>) -> Reply {
    match args {
        [id, digest] => approved(id, Decision::Once, digest, facts),
        [id, digest, flag] if flag == "--workspace" => {
            approved(id, Decision::Workspace, digest, facts)
        }
        _ => reply(1, &[USER_USAGE]),
    }
}

/// `deny-shown <id> <digest>`: `deny` for a person who confirmed in a frontend.
pub(crate) fn deny_shown_command(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let [id, digest] = args else {
        return reply(1, &[USER_USAGE]);
    };

    match deny_shown(id, digest, facts, now) {
        Ok(()) => reply_owned(0, &[format!("denied {}", short_id(id))]),
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}

/// The request is denied and the denial recorded.
fn settle_denied(found: &Record, facts: &Facts<'_>, now: i64) -> Result<(), DenyError> {
    let next = deny_record(found, facts, now)?;

    audit(facts.meta, "denied", &next, now, &[]);
    history::record(
        facts.meta,
        &next.ws,
        now,
        &Event {
            what: "denied",
            program: next.argv.first().map_or("", String::as_str),
            tainted: next.tainted,
            decision: None,
            ran: None,
        },
    );

    Ok(())
}

/// Deny the request the user was shown: `digest` is what they read, and a request that changed since is not denied. The pane's own
/// confirmation stands in for the question `deny` asks.
pub(crate) fn deny_shown(
    id: &str,
    digest: &str,
    facts: &Facts<'_>,
    now: i64,
) -> Result<(), DenyError> {
    let current = read_request(facts.meta, id)
        .filter(|record| record.digest == digest)
        .ok_or(DenyError::Changed)?;

    settle_denied(&current, facts, now)
}

/// `deny`, after the usual user checks.
pub(crate) fn deny(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let (found, _) = match confirmed(args, facts, now, &|_| "Deny this request? [y/N] ") {
        Ok(chosen) => chosen,
        Err(refusal) => return refusal,
    };

    match settle_denied(&found, facts, now) {
        Ok(()) => reply_owned(0, &[format!("denied {}", short_id(&found.id))]),
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}
