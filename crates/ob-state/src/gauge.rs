//! How full a workspace's context window is, from the hook's side files.

use serde::Deserialize;
use serde_json::Value;

/// A context reading older than this shows no gauge.
const CONTEXT_STALE_MS: f64 = 10.0 * 60_000.0;

/// A compaction this recent marks the gauge.
const COMPACT_SHOWN_MS: f64 = 30.0 * 60_000.0;

/// What a busy card shows about the context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Gauge {
    pub pct: u64,
    /// It was compacted not long ago.
    #[serde(default)]
    pub compacted: bool,
}

/// `pct` rounded half up and held to 0 through 100, as `Math.round` and `Math.min/max` leave it.
pub(crate) fn percent(pct: f64) -> u64 {
    let rounded = (pct + 0.5).floor().clamp(0.0, 100.0);

    (0..=100_u32)
        .find(|candidate| (f64::from(*candidate) - rounded).abs() < 0.5)
        .map_or(0, u64::from)
}

/// The gauge of a context file and the turn file beside it, or none without a reading fresh at `now`.
#[must_use]
pub fn gauge_of(context: &Value, turn: Option<&Value>, now: f64) -> Option<Gauge> {
    let number = |raw: &Value, key: &str| raw.get(key).and_then(Value::as_f64);
    let at = number(context, "at")?;
    let pct = number(context, "pct")?;

    if now - at > CONTEXT_STALE_MS {
        return None;
    }

    let compacted = turn
        .and_then(|summary| number(summary, "compactedAt"))
        .is_some_and(|when| now - when < COMPACT_SHOWN_MS);

    Some(Gauge {
        pct: percent(pct),
        compacted,
    })
}
