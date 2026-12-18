//! `overbridge request deny <id>`: the user reads the whole request, confirms at a terminal, and the request is marked denied (`decideCommand` in
//! `src/request-cmd.ts`). `approve` is not here yet: it runs the command, and still runs in TypeScript.

use serde_json::json;

use crate::history::{self, Event};
use crate::reply::{Facts, Reply, USER_USAGE, reply, reply_owned};
use crate::store::{Record, Status, StoreError, audit, find_by_prefix, read_request, transition};
use crate::view::{describe_request, short_id};

/// Why a request could not be denied.
#[derive(Debug, thiserror::Error)]
enum DenyError {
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

/// `deny`, after the usual user checks. The flags are those `show` and `approve` take: only `--workspace` is accepted.
pub(crate) fn deny(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let Some((id, flags)) = args.split_first().filter(|(id, _)| !id.is_empty()) else {
        return reply(1, &[USER_USAGE]);
    };

    if flags.iter().any(|flag| flag != "--workspace") {
        return reply(1, &[USER_USAGE]);
    }
    let found = match find_by_prefix(facts.meta, id) {
        Ok(found) => found,
        Err(problem) => return reply_owned(1, &[format!("overbridge request: {problem}")]),
    };

    let Some(confirm) = facts.confirm else {
        return reply(
            1,
            &["overbridge request: approving and denying need a terminal: run it in a terminal"],
        );
    };
    let mut question = describe_request(&found, now);

    question.push(String::new());
    question.push("Deny this request? [y/N] ".to_owned());

    if !confirm(&question.join("\n")) {
        return reply(1, &["not confirmed: nothing changed"]);
    }

    match deny_record(&found, facts, now) {
        Ok(next) => {
            audit(facts.meta, "denied", &next, now);
            history::record(
                facts.meta,
                &next.ws,
                now,
                &Event {
                    what: "denied",
                    program: next.argv.first().map_or("", String::as_str),
                    tainted: next.tainted,
                    decision: None,
                },
            );

            reply_owned(0, &[format!("denied {}", short_id(&found.id))])
        }
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}
