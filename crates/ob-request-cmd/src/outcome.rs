//! What an agent is told of a request: the command's own output and exit code once it ran, else a bracketed note.

use crate::reply::{Facts, Reply, reply, reply_owned};
use crate::store::{Record, Status, read_request};
use crate::view::short_id;

/// Exit codes an agent can branch on, besides the command's own.
pub(crate) const EXIT_PENDING: i32 = 75;
pub(crate) const EXIT_EXPIRED: i32 = 76;
pub(crate) const EXIT_REFUSED: i32 = 77;

/// Seconds an agent waits for the user without `--wait`.
pub(crate) const DEFAULT_WAIT_SECONDS: i64 = 100;
const POLL_MS: i64 = 500;

/// Polls until the request settles or `seconds` pass; none when it vanished.
pub(crate) fn wait_for(facts: &Facts<'_>, id: &str, seconds: i64) -> Option<Record> {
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

/// Exit, time and why output may be cut.
fn finish_note(record: &Record) -> String {
    let Some(result) = &record.result else {
        return "exit none".to_owned();
    };
    let cut = if record.stop {
        ", the user stopped it"
    } else if result.timed_out {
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

pub(crate) fn outcome_reply(record: &Record, now: i64) -> Reply {
    let status = record.status_at(now);
    let id = short_id(&record.id);

    match status {
        Status::Done | Status::Failed => finished_reply(record, status, id),
        Status::Denied => {
            let note = record
                .note
                .as_ref()
                .map_or_else(String::new, |note| format!(" The user's note: {note}"));

            reply(
                EXIT_REFUSED,
                &[&format!(
                    "[request {id}: the user denied it. Do not ask again. Do not look for another way to run it.{note}]"
                )],
            )
        }
        Status::Expired => reply(
            EXIT_EXPIRED,
            &[&format!(
                "[request {id}: expired with no decision. If it is still needed, ask the user in chat.]"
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
                    "[request {id}: a sudo command never runs from a request. The user can run it in a terminal: {}]",
                    quoted.join(" ")
                )],
            )
        }
        Status::Pending | Status::Running => reply(
            EXIT_PENDING,
            &[&format!(
                "[request {id}: {}. Check again with: overbridge request wait {}]",
                status.name(),
                record.id
            )],
        ),
    }
}
