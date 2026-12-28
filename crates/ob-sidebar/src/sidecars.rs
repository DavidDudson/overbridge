//! The small files a card reads beside its workspace: the priority report, the pressure state and the proposal batch.

use std::collections::BTreeSet;

pub use ob_view::cards::pending_proposals;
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
