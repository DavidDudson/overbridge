//! Row helpers shared by both lists: the CI state, the failing and pending check names, the CI gates and the first-seen time
//! (ports of `ciFromRollup` in `src/pr-look.ts`, `failingChecks` in `src/nudge.ts`, `src/ci-gate.ts` and `carrySeenAt` in `src/silence.ts`).

use std::collections::{BTreeSet, HashMap};

use regex::Regex;
use serde_json::{Map, Value};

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
        .filter(|check| match &check.status {
            Some(status) => {
                status == "COMPLETED"
                    && FAILED_CONCLUSIONS.contains(&check.conclusion.as_deref().unwrap_or(""))
            }
            None => FAILED_STATES.contains(&check.state.as_deref().unwrap_or("")),
        })
        .filter_map(|check| check.label())
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_FAILING)
        .collect()
}

fn is_running(check: &Check) -> bool {
    match &check.status {
        Some(status) => status != "COMPLETED",
        None => matches!(check.state.as_deref(), Some("PENDING" | "EXPECTED")),
    }
}

/// The sorted names of the checks still running.
#[must_use]
pub fn pending_checks(checks: &[Check]) -> Vec<String> {
    checks
        .iter()
        .filter(|check| is_running(check))
        .map(|check| check.label().unwrap_or("").to_owned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

fn only_gates(row: &Map<String, Value>, gate: Option<&Regex>) -> bool {
    let Some(gate) = gate else { return false };
    let pending = row
        .get("pending")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    row.get("ci").and_then(Value::as_str) == Some("pending")
        && row.get("checksCut") != Some(&Value::Bool(true))
        && !pending.is_empty()
        && pending
            .iter()
            .all(|value| value.as_str().is_some_and(|name| gate.is_match(name)))
}

/// A row with its CI gates applied: a pending row whose pending checks are all gates reads as passing, with `gated` set.
/// A row gated before is first put back to pending, so a gate that no longer applies lets it go.
#[must_use]
pub fn gate_row(row: &Value, gate: Option<&Regex>) -> Value {
    let Some(fields) = row.as_object() else {
        return row.clone();
    };
    let was_gated = fields
        .get("gated")
        .is_some_and(|gated| !matches!(gated, Value::Null | Value::Bool(false)));
    let mut raw = fields.clone();
    if was_gated {
        raw.shift_remove("gated");
        raw.insert("ci".into(), "pending".into());
    }
    if only_gates(&raw, gate) {
        raw.insert("ci".into(), "success".into());
        raw.insert("gated".into(), true.into());
    }
    Value::Object(raw)
}

/// `rows` with each repo's gates applied; `gate_of` gives the pattern of a repo slug (`owner/name`).
#[must_use]
pub fn gate_rows(rows: &[Value], gate_of: impl Fn(&str) -> Option<Regex>) -> Vec<Value> {
    rows.iter()
        .map(|row| {
            let slug = row.get("repo").and_then(Value::as_str).unwrap_or("");
            gate_row(row, gate_of(slug).as_ref())
        })
        .collect()
}

/// `rows` with each one's first sighting: kept from `previous` for a URL already listed, else `now` (ISO).
#[must_use]
pub fn carry_seen_at(rows: &[Value], previous: &[Value], now: &str) -> Vec<Value> {
    let seen: HashMap<&str, &str> = previous
        .iter()
        .filter_map(|row| {
            let at = row
                .get("seenAt")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())?;
            Some((row.get("url").and_then(Value::as_str)?, at))
        })
        .collect();
    rows.iter()
        .map(|row| {
            let mut out = row.as_object().cloned().unwrap_or_default();
            let at = row
                .get("url")
                .and_then(Value::as_str)
                .and_then(|url| seen.get(url).copied())
                .unwrap_or(now);
            out.insert("seenAt".into(), at.into());
            Value::Object(out)
        })
        .collect()
}
