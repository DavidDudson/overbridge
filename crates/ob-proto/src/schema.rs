//! JSON Schema export. `proto/schemas` is generated from this list.

use schemars::{JsonSchema, schema_for};
use serde_json::{Map, Value};

use crate::agent::{self, TurnSummary};
use crate::gui;
use crate::history::HistoryRecord;
use crate::hook;
use crate::state::State;

/// Sorts every object's keys: ob-gh enables `serde_json`'s `preserve_order` workspace-wide, so otherwise
/// a workspace build emits insertion order and a single-crate build sorted order.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|left, right| left.0.cmp(&right.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(key, child)| (key, sorted(child)))
                    .collect::<Map<_, _>>(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other @ (Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)) => other,
    }
}

fn schema_of<T: JsonSchema>() -> Value {
    sorted(serde_json::to_value(schema_for!(T)).unwrap_or(Value::Null))
}

/// Every exported schema as (file stem, schema), in a stable order.
#[must_use]
pub fn all() -> Vec<(&'static str, Value)> {
    vec![
        ("hook-input", schema_of::<hook::Input>()),
        ("hook-output", schema_of::<hook::Output>()),
        ("hook-decision", schema_of::<hook::Decision>()),
        ("state", schema_of::<State>()),
        ("agent-state", schema_of::<agent::File>()),
        ("agent-turn", schema_of::<TurnSummary>()),
        ("history-record", schema_of::<HistoryRecord>()),
        ("gui-hello", schema_of::<gui::Hello>()),
        ("gui-changed", schema_of::<gui::Changed>()),
        ("gui-snapshot", schema_of::<gui::Snapshot>()),
        ("gui-resync", schema_of::<gui::Resync>()),
        ("gui-sidebar", schema_of::<gui::Sidebar>()),
        ("gui-agent", schema_of::<gui::Agent>()),
        ("gui-top", schema_of::<gui::Top>()),
        ("gui-automation", schema_of::<gui::Automation>()),
        ("gui-releases", schema_of::<gui::Releases>()),
        ("gui-settings", schema_of::<gui::ConfigSettings>()),
        ("gui-departures", schema_of::<gui::Departures>()),
        ("gui-labels", schema_of::<gui::Labels>()),
        ("gui-work-index", schema_of::<gui::WorkIndex>()),
        ("gui-finished", schema_of::<gui::Finished>()),
        ("gui-finished-summary", schema_of::<gui::FinishedSummary>()),
        ("gui-finished-turns", schema_of::<gui::FinishedTurns>()),
        ("gui-finished-turn", schema_of::<gui::FinishedTurnText>()),
        ("gui-worklist", schema_of::<gui::Worklist>()),
        ("gui-prs", schema_of::<gui::Prs>()),
        ("gui-stats", schema_of::<gui::Stats>()),
        ("gui-perf", schema_of::<gui::perf::Perf>()),
        ("gui-procs", schema_of::<gui::perf::Procs>()),
        (
            "gui-check-queue",
            schema_of::<gui::check_queue::CheckQueue>(),
        ),
        ("gui-checks", schema_of::<gui::checks::Checks>()),
        ("gui-ws-checks", schema_of::<gui::ws_checks::WsChecks>()),
        ("gui-turns", schema_of::<gui::Turns>()),
        ("gui-requests", schema_of::<gui::Requests>()),
        ("gui-proposals", schema_of::<gui::Proposals>()),
        ("gui-armadas", schema_of::<gui::Armadas>()),
        ("gui-milestones", schema_of::<gui::Milestones>()),
        ("gui-armada-summary", schema_of::<gui::ArmadaSummary>()),
        ("gui-repos", schema_of::<gui::Repos>()),
        ("gui-checkout", schema_of::<gui::RepoCheckout>()),
        ("gui-artifacts", schema_of::<gui::Artifacts>()),
        ("gui-review", schema_of::<gui::Review>()),
        ("gui-held", schema_of::<gui::HeldReview>()),
        ("gui-pr-threads", schema_of::<gui::PrThreads>()),
        ("gui-ticket", schema_of::<gui::TicketDoc>()),
        ("gui-diff", schema_of::<gui::DiffView>()),
        ("gui-diff-panel", schema_of::<gui::DiffPanel>()),
        ("gui-spawn", schema_of::<gui::SpawnSpec>()),
        ("gui-tasks", schema_of::<gui::TaskStatus>()),
        ("gui-inbox", schema_of::<gui::Inbox>()),
        ("gui-feedback", schema_of::<gui::Feedback>()),
        ("gui-apps", schema_of::<gui::Apps>()),
        ("gui-apps-usage", schema_of::<gui::AppsUsage>()),
        ("gui-diff-notes", schema_of::<gui::DiffNotes>()),
        ("gui-local", schema_of::<gui::LocalWork>()),
        ("gui-menu", schema_of::<gui::TopMenu>()),
        ("gui-bindings", schema_of::<gui::Bindings>()),
        ("gui-components", schema_of::<gui::Components>()),
        ("click", schema_of::<crate::clicks::ClickRecord>()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn exports_every_schema_once_and_non_null() {
        let all = all();
        let names: Vec<_> = all.iter().map(|(name, _)| *name).collect();
        assert_eq!(
            names,
            [
                "hook-input",
                "hook-output",
                "hook-decision",
                "state",
                "agent-state",
                "agent-turn",
                "history-record",
                "gui-hello",
                "gui-changed",
                "gui-snapshot",
                "gui-resync",
                "gui-sidebar",
                "gui-agent",
                "gui-top",
                "gui-automation",
                "gui-releases",
                "gui-settings",
                "gui-departures",
                "gui-labels",
                "gui-work-index",
                "gui-finished",
                "gui-finished-summary",
                "gui-finished-turns",
                "gui-finished-turn",
                "gui-worklist",
                "gui-prs",
                "gui-stats",
                "gui-perf",
                "gui-procs",
                "gui-check-queue",
                "gui-checks",
                "gui-ws-checks",
                "gui-turns",
                "gui-requests",
                "gui-proposals",
                "gui-armadas",
                "gui-milestones",
                "gui-armada-summary",
                "gui-repos",
                "gui-checkout",
                "gui-artifacts",
                "gui-review",
                "gui-held",
                "gui-pr-threads",
                "gui-ticket",
                "gui-diff",
                "gui-diff-panel",
                "gui-spawn",
                "gui-tasks",
                "gui-inbox",
                "gui-feedback",
                "gui-apps",
                "gui-apps-usage",
                "gui-diff-notes",
                "gui-local",
                "gui-menu",
                "gui-bindings",
                "gui-components",
                "click"
            ]
        );
        assert!(
            all.iter()
                .all(|(_, schema)| schema.get("$schema").is_some()),
            "each schema names its draft"
        );
    }

    #[test]
    fn sorted_orders_keys_at_every_depth() {
        let value: Value =
            serde_json::from_str(r#"{"b":{"z":1,"a":[{"y":1,"x":2}]},"a":0}"#).unwrap();
        let text = serde_json::to_string(&sorted(value)).unwrap();
        assert_eq!(text, r#"{"a":0,"b":{"a":[{"x":2,"y":1}],"z":1}}"#);
    }

    #[test]
    fn input_schema_lists_the_events() {
        let (_, schema) = &all()[0];
        let text = schema.to_string();
        assert!(
            text.contains("SubagentStop"),
            "event enum is in the schema: {text}"
        );
    }
}
