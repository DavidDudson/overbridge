//! The small files a card reads beside its workspace: the priority report, the pressure state and the proposal batch
//! (`readPriorityReportCached`, `readAsleepCached` and `pendingProposals`).

use std::collections::BTreeSet;

use serde_json::{Map, Value};

fn has_text(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(Value::is_string)
}

fn has_number(map: &Map<String, Value>, key: &str) -> bool {
    map.get(key).is_some_and(Value::is_number)
}

/// Whether `value` is the priority record of one workspace: its class, nice, background flag, process counts and pids.
fn is_priority(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        has_text(map, "class")
            && has_number(map, "nice")
            && map.get("background").is_some_and(Value::is_boolean)
            && has_number(map, "procs")
            && has_number(map, "stuck")
            && map
                .get("backgroundPids")
                .and_then(Value::as_array)
                .is_some_and(|pids| pids.iter().all(Value::is_number))
    })
}

/// The workspaces whose processes are still at a lower class's nice, from the priority report; a malformed report names none.
#[must_use]
pub fn stuck_workspaces(report: &Value) -> BTreeSet<String> {
    let Some(map) = report.as_object().filter(|map| has_number(map, "at")) else {
        return BTreeSet::new();
    };
    let Some(workspaces) = map.get("workspaces").and_then(Value::as_object) else {
        return BTreeSet::new();
    };

    workspaces
        .iter()
        .filter(|(_, found)| {
            is_priority(found)
                && found
                    .get("stuck")
                    .and_then(Value::as_f64)
                    .is_some_and(|stuck| stuck != 0.0)
        })
        .map(|(name, _)| name.clone())
        .collect()
}

/// The workspaces with something asleep, from the pressure state; a malformed file names none.
#[must_use]
pub fn asleep_workspaces(state: &Value) -> BTreeSet<String> {
    let sleepers = state
        .as_object()
        .and_then(|map| map.get("asleep"))
        .and_then(Value::as_array);

    sleepers
        .into_iter()
        .flatten()
        .filter(|sleeper| sleeper.get("pids").is_some_and(Value::is_array))
        .filter_map(|sleeper| sleeper.get("ws").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// Whether `value` is a stored proposal: every field present and of the right kind.
fn is_proposal(value: &Value) -> bool {
    value.as_object().is_some_and(|map| {
        let word = |key: &str, words: &[&str]| {
            map.get(key)
                .and_then(Value::as_str)
                .is_some_and(|text| words.contains(&text))
        };

        has_number(map, "id")
            && has_text(map, "dir")
            && has_text(map, "file")
            && word(
                "kind",
                &["rules", "docs", "markdown", "comments", "code", "other"],
            )
            && has_text(map, "why")
            && has_text(map, "diff")
            && word(
                "status",
                &["pending", "approved", "denied", "changed", "edited"],
            )
            && has_number(map, "rev")
    })
}

/// How many proposals of a workspace's batch wait for the user's decision.
#[must_use]
pub fn pending_proposals(batch: &Value) -> usize {
    let Some(map) = batch
        .as_object()
        .filter(|map| map.get("v").and_then(Value::as_f64) == Some(1.0))
    else {
        return 0;
    };

    map.get("proposals")
        .and_then(Value::as_array)
        .map_or(0, |all| {
            all.iter()
                .filter(|proposal| {
                    is_proposal(proposal)
                        && proposal.get("status").and_then(Value::as_str) == Some("pending")
                })
                .count()
        })
}
