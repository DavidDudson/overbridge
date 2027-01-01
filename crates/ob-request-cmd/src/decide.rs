//! A request runs exactly as shown, after the user reads it all and confirms at a terminal.

use serde_json::{Value, json};

use crate::history::{self, Event};
use crate::outcome::outcome_reply;
use crate::reply::{Facts, Reply, USER_USAGE, reply, reply_owned};
use crate::run::{self, Decision};
use crate::store::{Record, Status, StoreError, audit, find_by_prefix, read_request, transition};
use crate::view::{describe_request, short_id};

const NOTE_MAX_CHARS: usize = 1000;

#[derive(Debug, thiserror::Error)]
pub(crate) enum DenyError {
    #[error("no such request (or it changed since it was shown)")]
    Changed,
    #[error("the request is {0}")]
    Settled(&'static str),
    #[error(transparent)]
    Store(#[from] StoreError),
}

fn one_line_note(text: &str) -> Option<String> {
    let line: String = text
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect();
    let kept: String = line.trim().chars().take(NOTE_MAX_CHARS).collect();

    (!kept.is_empty()).then_some(kept)
}

fn deny_record(
    found: &Record,
    note: Option<&str>,
    facts: &Facts<'_>,
    now: i64,
) -> Result<Record, DenyError> {
    let current = read_request(facts.meta, &found.id)
        .filter(|record| record.digest == found.digest)
        .ok_or(DenyError::Changed)?;
    let mut patch = vec![
        ("status", json!(Status::Denied.name())),
        ("decidedAt", json!(now)),
    ];
    patch.extend(
        note.and_then(one_line_note)
            .map(|note| ("note", Value::String(note))),
    );
    let next = transition(
        facts.meta,
        &found.id,
        &[Status::Pending, Status::Manual],
        &patch,
        now,
    )?;

    next.ok_or_else(|| DenyError::Settled(current.status_at(now).name()))
}

/// Only `--workspace` is accepted; `ending` is the question's last line, given whether a grant was asked for.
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
            &["overbridge request: run this in a terminal to approve or deny"],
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

/// Runs the request as shown once; `--workspace` also lets the workspace run it again while no outside text is in play.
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

/// `approve-shown <id> <digest> [--workspace]`: the daemon's half of an approval confirmed in a frontend.
///
/// The digest means a request changed since runs nothing.
///
/// Refused under an agent like `approve`.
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
    let (id, digest, note) = match args {
        [id, digest] => (id, digest, None),
        [id, digest, flag, note] if flag == "--note" => (id, digest, Some(note.as_str())),
        _ => return reply(1, &[USER_USAGE]),
    };

    match deny_shown(id, digest, note, facts, now) {
        Ok(()) => reply_owned(0, &[format!("denied {}", short_id(id))]),
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}

/// `stop-shown <id> <digest>`: asks the runner of a handed command to stop it.
pub(crate) fn stop_shown(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let [id, digest] = args else {
        return reply(1, &[USER_USAGE]);
    };
    let running = read_request(facts.meta, id)
        .filter(|record| record.digest == *digest && record.why_you.is_some());
    let stopped = running.map(|record| {
        let patch = [("stop", json!(true))];

        transition(facts.meta, &record.id, &[Status::Running], &patch, now)
    });

    match stopped {
        Some(Ok(Some(_))) => reply_owned(0, &[format!("stopping {}", short_id(id))]),
        Some(Err(err)) => reply_owned(1, &[format!("overbridge request: {err}")]),
        None | Some(Ok(None)) => reply(1, &["overbridge request: that command is not running"]),
    }
}

fn settle_denied(
    found: &Record,
    note: Option<&str>,
    facts: &Facts<'_>,
    now: i64,
) -> Result<(), DenyError> {
    let next = deny_record(found, note, facts, now)?;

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

/// A request changed since `digest` was read is not denied; the pane's confirmation replaces `deny`'s question.
pub(crate) fn deny_shown(
    id: &str,
    digest: &str,
    note: Option<&str>,
    facts: &Facts<'_>,
    now: i64,
) -> Result<(), DenyError> {
    let current = read_request(facts.meta, id)
        .filter(|record| record.digest == digest)
        .ok_or(DenyError::Changed)?;

    settle_denied(&current, note, facts, now)
}

pub(crate) fn deny(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let (found, _) = match confirmed(args, facts, now, &|_| "Deny this request? [y/N] ") {
        Ok(chosen) => chosen,
        Err(refusal) => return refusal,
    };

    match settle_denied(&found, None, facts, now) {
        Ok(()) => reply_owned(0, &[format!("denied {}", short_id(&found.id))]),
        Err(reason) => reply_owned(1, &[format!("overbridge request: {reason}")]),
    }
}
