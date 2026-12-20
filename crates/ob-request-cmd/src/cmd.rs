//! `overbridge request`: what an agent sees of its own requests (`status`, `wait`) and the user's side that only reads or revokes
//! (`ls`, `show`, `grants`, `revoke`), over injected facts so the whole flow is testable (`src/request-cmd.ts`).

use ob_argv::{Opt, parse};

use crate::error::CommandError;
use crate::outcome::{DEFAULT_WAIT_SECONDS, EXIT_REFUSED, outcome_reply, wait_for};
use crate::reply::{Facts, Reply, USAGE, USER_USAGE, reply, reply_owned};
use crate::store::{
    Record, Status, StoreError, find_by_prefix, list_grants, list_requests, read_request,
    revoke_grants,
};
use crate::view::{age_text, describe_request, short_id};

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

/// The user's side. Refused under an agent.
fn user_command(sub: &str, args: &[String], facts: &Facts<'_>) -> Result<Reply, StoreError> {
    if facts.under_agent || facts.admin {
        return Ok(reply(
            EXIT_REFUSED,
            &[
                "overbridge request: approving, denying and listing requests are the user's: run this from a terminal outside Claude, in no admin workspace",
            ],
        ));
    }
    let now = (facts.now)();

    match sub {
        "ls" => Ok(list_command(args, facts, now)),
        "grants" => Ok(grants_command(facts, now)),
        "show" => Ok(show_command(args, facts, now)),
        "revoke" => revoke_command(args, facts, now),
        "deny" => Ok(crate::decide::deny(args, facts, now)),
        "approve" => Ok(crate::decide::approve(args, facts, now)),
        "approve-shown" => Ok(crate::decide::approve_shown(args, facts)),
        "deny-shown" => Ok(crate::decide::deny_shown_command(args, facts, now)),
        _ => Ok(reply(1, &[USER_USAGE])),
    }
}

/// The id and the seconds to wait of `status` and `wait`: one id and an optional `--wait`. The error is what the TypeScript parser throws.
fn parse_follow_up(rest: &[String]) -> Result<(String, i64), CommandError> {
    let parsed = parse(
        rest,
        &[Opt {
            name: "--wait",
            value: true,
        }],
    )?;
    let seconds = parsed
        .value("--wait")
        .map_or(Some(DEFAULT_WAIT_SECONDS), crate::submit::js_integer);

    match (parsed.positionals(), seconds) {
        ([id], Some(count)) if count >= 0 => Ok((id.clone(), count)),
        _ => Err(CommandError::Usage),
    }
}

/// The reply to `overbridge request ${args}`; the error is a failure to print as `overbridge: <it>`.
pub(crate) fn route(args: &[String], facts: &Facts<'_>) -> Result<Reply, CommandError> {
    let first = args.first().map(String::as_str);
    let help = matches!(first, None | Some("help" | "--help"));

    if !facts.enabled && !help {
        return Ok(reply(
            EXIT_REFUSED,
            &[
                "overbridge request: requests are turned off (request.enabled is false in the root config.yml)",
            ],
        ));
    }
    let rest = args.get(1..).unwrap_or_default();

    match first {
        Some(sub @ ("status" | "wait")) => {
            parse_follow_up(rest).map(|(id, seconds)| follow_up(sub == "wait", &id, seconds, facts))
        }
        Some(
            sub @ ("ls" | "show" | "approve" | "grants" | "revoke" | "deny" | "approve-shown"
            | "deny-shown"),
        ) => user_command(sub, rest, facts).map_err(CommandError::from),
        None => Ok(reply(1, &[USAGE, USER_USAGE])),
        Some("help" | "--help") => Ok(reply(0, &[USAGE, USER_USAGE])),
        Some(_) => crate::submit::submit(args, facts),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::{DEFAULT_WAIT_SECONDS, parse_follow_up};

    fn words(list: &Value) -> Vec<String> {
        list.as_array()
            .expect("args")
            .iter()
            .map(|word| word.as_str().expect("word").to_owned())
            .collect()
    }

    /// The TypeScript parser on every recorded `status` command line: the id it reads, or the message it throws.
    #[test]
    fn every_recorded_follow_up_parses_as_typescript_parsed_it() {
        let golden = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden/followup-parse.json");
        let cases: Value =
            serde_json::from_str(&std::fs::read_to_string(golden).expect("golden")).expect("json");
        let list = cases.as_array().expect("cases");

        assert_eq!(list.len(), 19);
        for case in list {
            let args = words(&case["args"]);
            let got = parse_follow_up(&args)
                .map(|(id, _)| id)
                .map_err(|err| err.to_string());
            let wanted = case["error"].as_str().map_or_else(
                || Ok(case["id"].as_str().expect("id").to_owned()),
                |message| Err(message.to_owned()),
            );

            assert_eq!(got, wanted, "{args:?}");
        }
    }

    #[test]
    fn the_wait_is_the_last_one_given_in_whole_seconds() {
        let seconds = |list: &[&str]| {
            let args: Vec<String> = list.iter().map(|word| (*word).to_owned()).collect();

            parse_follow_up(&args)
                .map(|(_, count)| count)
                .map_err(|err| err.to_string())
        };

        assert_eq!(
            [
                seconds(&["abc"]),
                seconds(&["abc", "--wait", "5"]),
                seconds(&["abc", "--wait=7"]),
                seconds(&["abc", "--wait", ""]),
                seconds(&["abc", "--wait", " 9 "]),
                seconds(&["abc", "--wait", "1e1"]),
                seconds(&["abc", "--wait", "3", "--wait", "4"]),
            ],
            [
                Ok(DEFAULT_WAIT_SECONDS),
                Ok(5),
                Ok(7),
                Ok(0),
                Ok(9),
                Ok(10),
                Ok(4)
            ]
        );
    }
}
