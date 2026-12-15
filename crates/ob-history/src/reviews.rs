//! Mob-review panels (`src/review-enrich.ts`, `src/review-metrics.ts`).

use serde_json::Value;

use crate::prices::Prices;
use crate::record::{Record, WsRecords};

/// The newest panels of the window, as the JSON array of `WindowView.reviews`: `latestPanels` over `panelsOf(ws, all records, prices)`
/// of each workspace in `within` (index-aligned with `all`), kept when at or after `since`, newest first, at most `REVIEW_CACHE_PANELS`.
#[must_use]
pub fn latest(
    _within: &[WsRecords<'_>],
    _all: &[(String, Vec<Record>)],
    _prices: Option<&Prices>,
    _since: f64,
) -> Value {
    Value::Null
}
