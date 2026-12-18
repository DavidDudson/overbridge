//! `overbridge request`: what an agent sees of its own requests (`status`, `wait`) and the user's side that only reads or revokes
//! (`ls`, `show`, `grants`, `revoke`), over injected facts so the whole flow is testable (`src/request-cmd.ts`).

use crate::outcome::{EXIT_REFUSED, outcome_reply};
use crate::reply::{Facts, Reply, USER_USAGE, reply, reply_owned};
use crate::store::{
    Record, Status, StoreError, find_by_prefix, list_grants, list_requests, read_request,
    revoke_grants,
};
use crate::view::{age_text, describe_request, short_id};

const USAGE: &str = "usage: overbridge request --why <text> [--cwd <dir>] [--timeout <s>] [--wait <s> | --no-wait] -- <program> [args...]\n       overbridge request status|wait <id> [--wait <s>]";

const DEFAULT_WAIT_SECONDS: i64 = 100;
const POLL_MS: i64 = 500;

fn wait_for(facts: &Facts<'_>, id: &str, seconds: i64) -> Option<Record> {
    let until = (facts.now)().saturating_add(seconds.saturating_mul(1000));

    loop {
        let record = read_request(facts.meta, id);
        let now = (facts.now)();

        if record
            .as_ref()
            .is_none_or(|found| found.status_at(now).is_terminal() || now >= until)
        {
            return record;
        }
        (facts.sleep)(POLL_MS);
    }
}

/// `status` and `wait`: an agent reads its own workspace's request by id; anyone else's looks missing.
fn follow_up(wait: bool, id: &str, seconds: i64, facts: &Facts<'_>) -> Reply {
    let found = read_request(facts.meta, id).filter(|record| Some(record.ws.as_str()) == facts.ws);
    let Some(record) = found else {
        return reply(EXIT_REFUSED, &["overbridge request: no such request"]);
    };
    let current = if wait {
        wait_for(facts, id, seconds).unwrap_or(record)
    } else {
        record
    };

    outcome_reply(&current, (facts.now)())
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn pad_end(text: &str, width: usize) -> String {
    format!("{text}{}", " ".repeat(width.saturating_sub(units(text))))
}

fn pad_start(text: &str, width: usize) -> String {
    format!("{}{text}", " ".repeat(width.saturating_sub(units(text))))
}

/// The first `max` UTF-16 units of `text`, cut at a character.
fn slice_units(text: &str, max: usize) -> String {
    let mut used = 0_usize;

    text.chars()
        .take_while(|letter| {
            used = used.saturating_add(letter.len_utf16());

            used <= max
        })
        .collect()
}

fn row(record: &Record, now: i64) -> String {
    let words: Vec<&str> = record.argv.iter().take(4).map(String::as_str).collect();

    format!(
        "{}  {}  {}  {}  {}{}",
        short_id(&record.id),
        pad_end(record.status_at(now).name(), 8),
        pad_end(&record.ws, 24),
        pad_start(&age_text(now.saturating_sub(record.created_at)), 4),
        if record.tainted {
            "TAINTED "
        } else {
            "        "
        },
        slice_units(&words.join(" "), 60)
    )
}

fn list_command(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let all = args.iter().any(|arg| arg == "--all");
    let rows: Vec<String> = list_requests(facts.meta)
        .iter()
        .filter(|record| all || matches!(record.status_at(now), Status::Pending | Status::Manual))
        .map(|record| row(record, now))
        .collect();

    if rows.is_empty() {
        reply(0, &["no requests"])
    } else {
        reply_owned(0, &rows)
    }
}

fn grants_command(facts: &Facts<'_>, now: i64) -> Reply {
    let rows: Vec<String> = list_grants(facts.meta, now)
        .iter()
        .map(|grant| {
            format!(
                "{}  {}  {}  ends in {}",
                grant.ws,
                grant.cwd,
                grant.argv_key.get(..8).unwrap_or(&grant.argv_key),
                age_text(grant.expires_at.saturating_sub(now))
            )
        })
        .collect();

    if rows.is_empty() {
        reply(0, &["no workspace grants"])
    } else {
        reply_owned(0, &rows)
    }
}

/// `show`: the request named by a prefix of its id, as the user would be asked about it.
fn show_command(args: &[String], facts: &Facts<'_>, now: i64) -> Reply {
    let Some((id, flags)) = args.split_first().filter(|(id, _)| !id.is_empty()) else {
        return reply(1, &[USER_USAGE]);
    };

    if flags.iter().any(|flag| flag != "--workspace") {
        return reply(1, &[USER_USAGE]);
    }

    match find_by_prefix(facts.meta, id) {
        Ok(found) => reply_owned(0, &describe_request(&found, now)),
        Err(problem) => reply_owned(1, &[format!("overbridge request: {problem}")]),
    }
}

fn revoke_command(args: &[String], facts: &Facts<'_>, now: i64) -> Result<Reply, StoreError> {
    let Some(ws) = args.first().filter(|ws| !ws.is_empty()) else {
        return Ok(reply(1, &[USER_USAGE]));
    };
    let count = revoke_grants(facts.meta, ws, None, now)?;

    Ok(reply_owned(
        0,
        &[format!("revoked {count} grant(s) of {ws}")],
    ))
}

/// The user's side. Refused under an agent. None for a word this port does not run.
fn user_command(
    sub: &str,
    args: &[String],
    facts: &Facts<'_>,
) -> Option<Result<Reply, StoreError>> {
    if facts.under_agent || facts.admin {
        return Some(Ok(reply(
            EXIT_REFUSED,
            &[
                "overbridge request: approving, denying and listing requests are the user's: run this from a terminal outside Claude, in no admin workspace",
            ],
        )));
    }
    let now = (facts.now)();

    match sub {
        "ls" => Some(Ok(list_command(args, facts, now))),
        "grants" => Some(Ok(grants_command(facts, now))),
        "show" => Some(Ok(show_command(args, facts, now))),
        "revoke" => Some(revoke_command(args, facts, now)),
        "deny" => Some(Ok(crate::decide::deny(args, facts, now))),
        "approve" => Some(Ok(crate::decide::approve(args, facts, now))),
        _ => None,
    }
}

/// `status` and `wait` from the command line: one id and an optional `--wait`; None for a shape this port leaves to the TypeScript parser.
fn follow_up_command(wait: bool, rest: &[String], facts: &Facts<'_>) -> Option<Reply> {
    let words: Vec<&str> = rest.iter().map(String::as_str).collect();
    let (id, seconds) = match words.as_slice() {
        [id] if !id.starts_with('-') => (*id, DEFAULT_WAIT_SECONDS),
        [id, "--wait", count] | ["--wait", count, id] if !id.starts_with('-') => {
            (*id, plain_count(count)?)
        }
        [id, option] | [option, id] if !id.starts_with('-') => {
            (*id, plain_count(option.strip_prefix("--wait=")?)?)
        }
        _ => return None,
    };

    Some(follow_up(wait, id, seconds, facts))
}

/// A whole number of seconds written in plain digits.
fn plain_count(text: &str) -> Option<i64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }

    text.parse().ok()
}

/// The reply to `overbridge request ${args}`, or None when the TypeScript CLI must answer.
pub(crate) fn route(args: &[String], facts: &Facts<'_>) -> Option<Result<Reply, StoreError>> {
    let first = args.first().map(String::as_str);
    let help = matches!(first, None | Some("help" | "--help"));

    if !facts.enabled && !help {
        return Some(Ok(reply(
            EXIT_REFUSED,
            &[
                "overbridge request: requests are turned off (request.enabled is false in the root config.yml)",
            ],
        )));
    }
    let rest = args.get(1..).unwrap_or_default();

    match first {
        Some(sub @ ("status" | "wait")) => follow_up_command(sub == "wait", rest, facts).map(Ok),
        Some(sub @ ("ls" | "show" | "approve" | "grants" | "revoke" | "deny")) => {
            user_command(sub, rest, facts)
        }
        None => Some(Ok(reply(1, &[USAGE, USER_USAGE]))),
        Some("help" | "--help") => Some(Ok(reply(0, &[USAGE, USER_USAGE]))),
        Some(_) => None,
    }
}
