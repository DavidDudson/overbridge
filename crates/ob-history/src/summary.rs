//! The per-workspace summary: `foldHistory`, `mergeSummaries` and the human stats (`src/history.ts`, `src/human-stats.ts`).

use serde_json::Value;

use crate::prices::Prices;
use crate::record::Record;

/// A workspace's folded history.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    json: Value,
}

impl Summary {
    /// The summary as `JSON.stringify` writes it.
    #[must_use]
    pub fn to_json(&self) -> Value {
        self.json.clone()
    }
}

/// `summarize(records, undefined, prices)`: the records need not be sorted.
#[must_use]
pub fn fold(_records: &[&Record], _prices: Option<&Prices>) -> Summary {
    Summary::default()
}

/// `mergeSummaries`: every workspace's summary added up.
#[must_use]
pub fn merge(_list: &[&Summary]) -> Summary {
    Summary::default()
}
