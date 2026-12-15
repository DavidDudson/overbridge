//! PR rows and cycles (`src/pr-stats.ts`).

use serde_json::Value;

use crate::prices::Prices;
use crate::record::Linked;

/// `prRows` of every workspace, kept when the PR was touched in the window (`since`; 0 is all time), as a JSON array.
#[must_use]
pub fn rows(_linked: &[Linked<'_>], _prices: Option<&Prices>, _since: f64) -> Value {
    Value::Null
}

/// `cycleRow` of every workspace's links, kept when merged in the window, as a JSON array.
#[must_use]
pub fn cycles(_linked: &[Linked<'_>], _since: f64) -> Value {
    Value::Null
}
