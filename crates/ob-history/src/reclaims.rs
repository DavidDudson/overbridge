//! Reclaimed workspaces, denials and engine errors (`src/reclaim-stats.ts`, `src/denial.ts`, `src/engine-error-stats.ts`).

use serde_json::Value;

use crate::record::{Record, WsRecords};

/// `reclaimRows(within)` as a JSON array.
#[must_use]
pub fn reclaims(_within: &[WsRecords<'_>]) -> Value {
    Value::Null
}

/// `denialRows(within)` as a JSON array.
#[must_use]
pub fn denials(_within: &[WsRecords<'_>]) -> Value {
    Value::Null
}

/// `errorRows(engineErrors, since)` as a JSON array.
#[must_use]
pub fn errors(_records: &[Record], _since: f64) -> Value {
    Value::Null
}
