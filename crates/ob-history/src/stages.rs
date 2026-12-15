//! Time per lifecycle stage (`src/stage-stats.ts`).

use serde_json::Value;

use crate::prices::Prices;
use crate::record::Record;

/// One stage's tally (`StageTally`).
#[derive(Debug, Clone, Default)]
pub struct StageTally {
    json: Value,
}

/// `workspaceStages(records, now, since, prices)`: the stage tallies of one workspace; `records` is its whole history.
#[must_use]
pub fn per_workspace(
    _records: &[Record],
    _now: f64,
    _since: f64,
    _prices: Option<&Prices>,
) -> Vec<StageTally> {
    Vec::new()
}

/// `mergeTallies(lists, STAGE_ORDER)`.
#[must_use]
pub fn merged(_lists: &[Vec<StageTally>]) -> Vec<StageTally> {
    Vec::new()
}

/// The tallies as the JSON array `JSON.stringify` writes.
#[must_use]
pub fn to_json(tallies: &[StageTally]) -> Value {
    Value::Array(tallies.iter().map(|t| t.json.clone()).collect())
}
