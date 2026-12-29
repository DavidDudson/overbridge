//! The `departures` view: the removed workspaces the cleanup log still holds.

use ob_proto::gui::{Departure, DepartureOutcome, Departures};
use serde::Deserialize;
use serde_json::Value;

/// What is read of one cleanup record; `ob_proto::state::CleanupRecord` owns the shape.
#[derive(Deserialize)]
struct Stored {
    ws: String,
    #[serde(rename = "atMs")]
    at_ms: u64,
    outcome: String,
    #[serde(default)]
    cause: String,
    #[serde(default)]
    pr: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Input {
    /// `state.json`'s cleanup log, the newest last.
    #[serde(default)]
    pub cleanups: Value,
}

/// A failed removal brought its workspace back, so it is no departure.
fn departure(record: Stored) -> Option<Departure> {
    let outcome = match (record.pr.as_deref(), record.cause.as_str()) {
        (Some("merged"), _) | (_, "merged") => DepartureOutcome::Merged,
        (Some("closed"), _) => DepartureOutcome::Closed,
        _ => DepartureOutcome::Removed,
    };

    (record.outcome == "removed").then_some(Departure {
        ws: record.ws,
        outcome,
        at_ms: record.at_ms,
    })
}

#[must_use]
pub fn departures(input: &Input) -> Departures {
    Departures {
        departures: input
            .cleanups
            .as_array()
            .into_iter()
            .flatten()
            .rev()
            .filter_map(|row| Stored::deserialize(row).ok())
            .filter_map(departure)
            .collect(),
    }
}
