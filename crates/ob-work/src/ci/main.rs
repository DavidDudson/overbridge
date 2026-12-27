//! `ci main`: each repo's default-branch CI as the watch last stored it, with no GitHub read of its own.

use std::fmt::Write as _;
use std::path::Path;

use ob_gh::{LogTarget, run_ids};
use serde_json::Value;

use super::logs::one_log;
use super::{Host, refuse};
use crate::{Exit, Io};

const NONE_YET: &str = "no current default-branch CI stored (the watch reads it every 5 minutes while `watch.enabled` is on): use `gh run list --branch <default>`";

/// A read older than this is not current, as the GUI has it.
const FRESH_MS: u64 = 1_800_000;

fn str_of<'row>(row: &'row Value, key: &str) -> &'row str {
    row.get(key).and_then(Value::as_str).unwrap_or_default()
}

const fn minutes(now: u64, then: u64) -> u64 {
    now.saturating_sub(then) / 60_000
}

fn failed_checks(row: &Value) -> impl Iterator<Item = &Value> {
    row.get("checks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|check| str_of(check, "result") == "failed")
}

fn line_of(row: &Value, now: u64) -> String {
    let mut out = format!(
        "{} ({}) {} {}",
        str_of(row, "repo"),
        str_of(row, "slug"),
        str_of(row, "branch"),
        str_of(row, "state"),
    );

    if let Some(since) = row.get("since").and_then(Value::as_u64) {
        let rerunning = if str_of(row, "state") == "running" {
            ", still red and rerunning,"
        } else {
            ""
        };

        write!(
            out,
            "{rerunning} first seen red {}m ago",
            minutes(now, since)
        )
        .unwrap_or_default();
    }
    let head: String = str_of(row, "head").chars().take(9).collect();

    if !head.is_empty() {
        write!(out, ", head {head}").unwrap_or_default();
    }
    let headline = str_of(row, "headline");

    if !headline.is_empty() {
        write!(out, " \"{headline}\"").unwrap_or_default();
    }

    if let Some(pr) = row.get("pr").and_then(Value::as_u64) {
        write!(out, " from PR #{pr}").unwrap_or_default();
    }

    for check in failed_checks(row) {
        let name = match str_of(check, "workflow") {
            "" => str_of(check, "name").to_owned(),
            workflow => format!("{workflow} / {}", str_of(check, "name")),
        };

        write!(out, "\n  failed: {name} {}", str_of(check, "url")).unwrap_or_default();
    }

    out
}

/// The failing step output of each failed check of `row` that is an Actions job.
fn logs_of(host: &dyn Host, row: &Value, tail: usize) -> (String, i32) {
    failed_checks(row)
        .filter_map(|check| run_ids(str_of(check, "url"))?.job)
        .take(super::logs::MAX_JOBS)
        .map(|job| one_log(host, str_of(row, "slug"), &LogTarget::Job(job), tail))
        .fold((String::new(), 0), |(out, code), (text, failed)| {
            (out + &text, code.max(failed))
        })
}

/// What `ci main` was asked for.
pub(super) struct Ask<'arg> {
    pub repo: Option<&'arg str>,
    pub logs: bool,
    pub tail: usize,
}

/// `ci main` over the stored read in `meta`.
pub(super) fn command(meta: &Path, host: &dyn Host, ask: &Ask<'_>, io: &mut Io<'_>) -> Exit {
    let now = io.now_ms;
    let Ok(Some(stored)) = ob_fs::read_json::<Value>(&meta.join("main-ci.json")) else {
        return refuse(io, NONE_YET);
    };
    let Some(at) = stored
        .get("at")
        .and_then(Value::as_u64)
        .filter(|at| now.saturating_sub(*at) <= FRESH_MS)
    else {
        return refuse(io, NONE_YET);
    };
    let rows: Vec<&Value> = ["repos", "others"]
        .into_iter()
        .filter_map(|key| stored.get(key)?.as_array())
        .flatten()
        .filter(|row| ask.repo.is_none_or(|repo| str_of(row, "repo") == repo))
        .collect();

    if let Some(repo) = ask.repo
        && rows.is_empty()
    {
        return refuse(io, &format!("no default-branch CI stored for {repo}"));
    }
    let mut out = format!("read {}m ago\n", minutes(now, at));
    let mut code = 0;

    for row in rows {
        writeln!(out, "{}", line_of(row, now)).unwrap_or_default();

        if ask.logs {
            let (text, failed) = logs_of(host, row, ask.tail);

            out.push_str(&text);
            code = code.max(failed);
        }
    }

    match io.out.write_all(out.as_bytes()) {
        Ok(()) => Exit::Code(code),
        Err(_) => Exit::Code(1),
    }
}

#[cfg(test)]
#[path = "main_tests.rs"]
mod tests;
