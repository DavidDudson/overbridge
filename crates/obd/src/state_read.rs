//! How obd reads `state.json`: a missing file is no state, a damaged one is an error that is
//! reported and never read as an empty state.

use std::path::Path;

use ob_proto::state::State;
use ob_proto::state_view::{self, Record, StateError};
use serde_json::{Map, Value};

/// The state; none when there is no file.
///
/// # Errors
/// The file could not be read, or is not JSON.
pub(crate) fn value(meta: &Path) -> Result<Option<Value>, StateError> {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))
}

/// Log damage for a caller that has no reply to put it in.
pub(crate) fn report(error: &dyn std::fmt::Display) {
    tracing::warn!(%error, "state.json is damaged");
}

/// [`value`], with damage logged.
pub(crate) fn reported(meta: &Path) -> Option<Value> {
    value(meta)
        .inspect_err(|error| report(error))
        .ok()
        .flatten()
}

/// The typed state for a caller that must tell no claims from unreadable ones: a missing file is
/// an empty state, a damaged one is none and is logged.
pub(crate) fn known(meta: &Path) -> Option<State> {
    let Some(found) = value(meta).inspect_err(|error| report(error)).ok()? else {
        return Some(State::default());
    };

    serde_json::from_value(found)
        .inspect_err(|error| report(error))
        .ok()
}

/// The typed state, with damage logged.
pub(crate) fn typed(meta: &Path) -> Option<State> {
    serde_json::from_value(reported(meta)?)
        .inspect_err(|error| report(error))
        .ok()
}

/// The claims of workspace `ws` as written; none, and logged, when they cannot be read.
pub(crate) fn repos<'a>(ws: &'a str, record: &'a Value) -> Option<&'a Map<String, Value>> {
    Record::of(ws, record)
        .and_then(Record::repos)
        .inspect_err(|error| report(error))
        .ok()
        .flatten()
}

/// The claimed repo names of `record`; none, and logged, when `repos` is not a mapping.
pub(crate) fn repo_names(record: Record<'_>) -> Vec<&str> {
    let _damaged = record.claims().inspect_err(|error| report(error));

    record.repo_names().unwrap_or_default()
}
