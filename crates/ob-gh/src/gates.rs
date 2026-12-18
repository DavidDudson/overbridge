//! Row helpers shared by both lists: the CI state, the failing and pending check names, the CI gates and the first-seen time
//! (ports of `ciFromRollup` in `src/pr-look.ts`, `failingChecks` in `src/nudge.ts`, `src/ci-gate.ts` and `carrySeenAt` in `src/silence.ts`).

use std::collections::{BTreeSet, HashMap};

use ob_prlist::{CheckFact, CheckOutcome, ci_ignoring_rabbit, is_rabbit_check};
use regex::Regex;
use serde_json::Value;

use crate::reviewers::Check;

/// Most failing checks a row names.
pub const MAX_FAILING: usize = 10;

const FAILED_CONCLUSIONS: [&str; 4] =
    ["FAILURE", "TIMED_OUT", "STARTUP_FAILURE", "ACTION_REQUIRED"];
const FAILED_STATES: [&str; 2] = ["FAILURE", "ERROR"];

/// GitHub's rollup `state` (`SUCCESS`, `FAILURE`, `ERROR`, `PENDING`, `EXPECTED`) as the row's `ci`.
#[must_use]
pub fn ci_from_rollup(state: Option<&str>) -> &'static str {
    match state {
        Some("SUCCESS") => "success",
        Some("FAILURE" | "ERROR") => "failure",
        Some("PENDING" | "EXPECTED") => "pending",
        _ => "none",
    }
}

/// The sorted names of the failed checks: a completed check run that failed, or a commit status in error. At most [`MAX_FAILING`].
#[must_use]
pub fn failing_checks(checks: &[Check]) -> Vec<String> {
    checks
        .iter()
        .filter(|ch| has_failed(ch) && !is_rabbit(ch))
        .filter_map(|ch| ch.label())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_FAILING)
        .collect()
}

fn has_failed(ch: &Check) -> bool {
    ch.status.as_ref().map_or_else(
        || FAILED_STATES.contains(&ch.state.as_deref().unwrap_or("")),
        |status| {
            status == "COMPLETED"
                && FAILED_CONCLUSIONS.contains(&ch.conclusion.as_deref().unwrap_or(""))
        },
    )
}

/// Whether a check is `CodeRabbit`'s, which is advisory and never counts toward CI.
pub(crate) fn is_rabbit(ch: &Check) -> bool {
    is_rabbit_check(ch.label().unwrap_or(""))
}

/// The row's `ci` for GitHub's rollup `state`, with `CodeRabbit`'s checks left out.
#[must_use]
pub(crate) fn ci_of_checks(state: Option<&str>, checks: &[Check]) -> &'static str {
    let facts: Vec<CheckFact<'_>> = checks
        .iter()
        .map(|ch| CheckFact {
            name: ch.label().unwrap_or(""),
            outcome: if has_failed(ch) {
                CheckOutcome::Failed
            } else if is_running(ch) {
                CheckOutcome::Running
            } else {
                CheckOutcome::Passed
            },
        })
        .collect();
    ci_ignoring_rabbit(state, &facts)
}

pub(crate) fn is_running(ch: &Check) -> bool {
    ch.status.as_ref().map_or(
        matches!(ch.state.as_deref(), Some("PENDING" | "EXPECTED")),
        |status| status != "COMPLETED",
    )
}

/// The sorted names of the checks still running.
#[must_use]
pub fn pending_checks(checks: &[Check]) -> Vec<String> {
    checks
        .iter()
        .filter(|ch| is_running(ch) && !is_rabbit(ch))
        .map(|ch| ch.label().unwrap_or("").to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// A row with its CI gates applied.
///
/// A pending row whose pending checks are all gates reads as passing, with `gated` set.
/// A row gated before is first put back to pending, so a gate that no longer applies lets it go.
#[must_use]
pub fn gate_row(row: &Value, gate: Option<&Regex>) -> Value {
    let test = |name: &str| gate.is_some_and(|group| group.is_match(name));
    let matches: &dyn Fn(&str) -> bool = &test;
    ob_prlist::gate_row(row, gate.map(|_| matches))
}

/// `rows` with each repo's gates applied; `gate_of` gives the pattern of a repo slug (`owner/name`).
#[must_use]
pub fn gate_rows(rows: &[Value], gate_of: impl Fn(&str) -> Option<Regex>) -> Vec<Value> {
    ob_prlist::gate_rows(rows, gate_of, |re: &Regex, name| re.is_match(name))
}

/// `rows` with each one's first sighting: kept from `previous` for a URL already listed, else `now` (ISO).
#[must_use]
pub fn carry_seen_at(rows: &[Value], previous: &[Value], now: &str) -> Vec<Value> {
    let seen: HashMap<&str, &str> = previous
        .iter()
        .filter_map(|result| {
            let at = result
                .get("seenAt")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())?;
            Some((result.get("url").and_then(Value::as_str)?, at))
        })
        .collect();
    rows.iter()
        .map(|row| {
            let mut out = row.as_object().cloned().unwrap_or_default();
            let at = row
                .get("url")
                .and_then(Value::as_str)
                .and_then(|unit| seen.get(unit).copied())
                .unwrap_or(now);
            out.insert("seenAt".into(), at.into());
            Value::Object(out)
        })
        .collect()
}
