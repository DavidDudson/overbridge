//! What one workspace's history adds up to, taken before the history is trimmed.

use crate::num::to_i64;
use crate::record::Record;
use crate::summary;

/// Time and tool calls over every finished turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Totals {
    /// Model and tool time.
    pub agent_ms: u64,
    /// On a permission prompt, a question or the next turn.
    pub waiting_ms: u64,
    pub tool_calls: u64,
}

fn whole(value: f64) -> u64 {
    u64::try_from(to_i64(value)).unwrap_or_default()
}

/// `None` when no turn finished, so nothing was measured.
#[must_use]
pub fn totals(records: &[Record]) -> Option<Totals> {
    let records: Vec<&Record> = records.iter().collect();
    let found = summary::fold(&records, None);

    (found.turns > 0.0).then(|| Totals {
        agent_ms: whole(found.model_ms + found.tool_ms),
        waiting_ms: whole(found.blocked_ms + found.idle_ms),
        tool_calls: whole(found.tool_calls),
    })
}
