//! `overbridge request`: what an agent sees of its own requests (`status`, `wait`) and the user's side that only reads or revokes
//! (`ls`, `show`, `grants`, `revoke`), over injected facts so the whole flow is testable (`src/request-cmd.ts`).

use std::path::Path;

use crate::store::{
    Record, Status, StoreError, list_grants, list_requests, read_request, revoke_grants,
};
use crate::view::{age_text, describe_request, short_id};

const USAGE: &str = "usage: overbridge request --why <text> [--cwd <dir>] [--timeout <s>] [--wait <s> | --no-wait] -- <program> [args...]\n       overbridge request status|wait <id> [--wait <s>]";
const USER_USAGE: &str = "user commands: overbridge request ls [--all] | show <id> | approve <id> [--workspace] | deny <id> | grants | revoke <workspace>";

/// Exit codes an agent can branch on, besides the command's own.
const EXIT_PENDING: i32 = 75;
const EXIT_EXPIRED: i32 = 76;
const EXIT_REFUSED: i32 = 77;

const DEFAULT_WAIT_SECONDS: i64 = 100;
const POLL_MS: i64 = 500;

/// What a command prints and the code it exits with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) code: i32,
    pub(crate) text: String,
}

fn reply(code: i32, lines: &[&str]) -> Reply {
    Reply {
        code,
        text: lines.join("\n"),
    }
}

fn reply_owned(code: i32, lines: &[String]) -> Reply {
    Reply {
        code,
        text: lines.join("\n"),
    }
}

/// The facts a command reads, apart from the store.
pub(crate) struct Facts<'a> {
    pub(crate) meta: &'a Path,
    /// The workspace this process is bound to, if any.
    pub(crate) ws: Option<&'a str>,
    pub(crate) now: &'a dyn Fn() -> i64,
    /// Waits for this many milliseconds.
    pub(crate) sleep: &'a dyn Fn(i64),
    /// `request.enabled`.
    pub(crate) enabled: bool,
    /// An agent runs this process (`CLAUDECODE`, or a `claude` ancestor). User commands refuse then.
    pub(crate) under_agent: bool,
    /// The bound workspace is an admin workspace: like an agent, it never decides requests.
    pub(crate) admin: bool,
}

/// The bracketed tail of a finished request: its exit, time and why its output may be cut.
fn finish_note(record: &Record) -> String {
    let Some(result) = &record.result else {
        return "exit none".to_owned();
    };
    let cut = if result.timed_out {
        ", timed out and was killed"
    } else if result.truncated {
        ", output cut at the limit"
    } else {
        ""
    };
    let exit = result
        .exit
        .map_or_else(|| "none".to_owned(), |code| code.to_string());

    format!("exit {exit}, {} ms{cut}", result.ms)
}

fn finished_reply(record: &Record, status: Status, id: &str) -> Reply {
    let code = record.result.as_ref().map_or(1, |result| {
        if result.timed_out {
            124
        } else {
            result
                .exit
                .and_then(|exit| i32::try_from(exit).ok())
                .unwrap_or(1)
        }
    });
    let mut lines: Vec<String> = Vec::new();

    if let Some(result) = record
        .result
        .as_ref()
        .filter(|result| !result.output.is_empty())
    {
        lines.push(
            result
                .output
                .strip_suffix('\n')
                .unwrap_or(&result.output)
                .to_owned(),
        );
    }
    lines.push(format!(
        "[request {id}: {}, {}]",
        status.name(),
        finish_note(record)
    ));

    reply_owned(code, &lines)
}

/// What an agent sees for a request in `record`'s state: its output and the command's own exit code when it ran.
pub(crate) fn outcome_reply(record: &Record, now: i64) -> Reply {
    let status = record.status_at(now);
    let id = short_id(&record.id);

    match status {
        Status::Done | Status::Failed => finished_reply(record, status, id),
        Status::Denied => reply(
            EXIT_REFUSED,
            &[&format!(
                "[request {id}: the user denied it; do not ask again, and do not look for another way to run it]"
            )],
        ),
        Status::Expired => reply(
            EXIT_EXPIRED,
            &[&format!(
                "[request {id}: expired with no decision; ask the user in chat if it is still needed]"
            )],
        ),
        Status::Refused => reply(
            EXIT_REFUSED,
            &[&format!(
                "[request {id}: refused: {}]",
                record.refusal.as_deref().unwrap_or("policy")
            )],
        ),
        Status::Manual => {
            let quoted: Vec<String> = record
                .argv
                .iter()
                .map(|arg| serde_json::Value::String(arg.clone()).to_string())
                .collect();

            reply(
                EXIT_REFUSED,
                &[&format!(
                    "[request {id}: a sudo command never runs from a request. The user can run it themselves from a terminal: {}]",
                    quoted.join(" ")
                )],
            )
        }
        Status::Pending | Status::Running => reply(
            EXIT_PENDING,
            &[&format!(
                "[request {id}: {}; check again with: overbridge request wait {}]",
                status.name(),
                record.id
            )],
        ),
    }
}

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

/// Why a prefix names no single request.
#[derive(Debug, thiserror::Error)]
enum PrefixError {
    #[error("give at least 6 characters of the id")]
    TooShort,
    #[error("no request starts with {0}")]
    NoMatch(String),
    #[error("{count} requests start with {prefix}: give more of the id")]
    Ambiguous { count: usize, prefix: String },
}

/// The record named by `id_or_prefix`: a full id, or a prefix of at least 6 characters that only one request has.
fn find_by_prefix(meta: &Path, id_or_prefix: &str) -> Result<Record, PrefixError> {
    if id_or_prefix.encode_utf16().count() < 6 {
        return Err(PrefixError::TooShort);
    }
    let mut hits: Vec<Record> = list_requests(meta)
        .into_iter()
        .filter(|record| record.id.starts_with(id_or_prefix))
        .collect();

    match (hits.pop(), hits.len()) {
        (Some(only), 0) => Ok(only),
        (None, _) => Err(PrefixError::NoMatch(id_or_prefix.to_owned())),
        (Some(_), more) => Err(PrefixError::Ambiguous {
            count: more.saturating_add(1),
            prefix: id_or_prefix.to_owned(),
        }),
    }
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
        Some(sub @ ("ls" | "show" | "grants" | "revoke")) => user_command(sub, rest, facts),
        None => Some(Ok(reply(1, &[USAGE, USER_USAGE]))),
        Some("help" | "--help") => Some(Ok(reply(0, &[USAGE, USER_USAGE]))),
        Some(_) => None,
    }
}
