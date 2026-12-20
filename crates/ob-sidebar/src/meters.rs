//! What a card reads of the hook's side files: the context gauge, the last turn's receipt and running tooling (`readGauge`,
//! `readReceipt` and `readTooling` of `src/gauge.ts` and `src/agent-state.ts`).

use serde_json::Value;

use crate::look::{Gauge, Receipt};

/// A context reading older than this shows no gauge.
const CONTEXT_STALE_MS: f64 = 10.0 * 60_000.0;

/// A compaction this recent marks the gauge.
const COMPACT_SHOWN_MS: f64 = 30.0 * 60_000.0;

/// A tooling marker older than this is a hook that never saw the command end.
const TOOLING_MAX_MS: f64 = 30.0 * 60_000.0;

fn number_in(raw: &Value, key: &str) -> Option<f64> {
    raw.get(key).and_then(Value::as_f64)
}

/// `pct` rounded half up and held to 0 through 100, as `Math.round` and `Math.min/max` leave it.
fn percent(pct: f64) -> u64 {
    let rounded = (pct + 0.5).floor().clamp(0.0, 100.0);

    (0..=100_u32)
        .find(|candidate| (f64::from(*candidate) - rounded).abs() < 0.5)
        .map_or(0, u64::from)
}

/// The gauge of a context file and the turn file beside it, or none without a reading fresh at `now`.
#[must_use]
pub fn gauge_of(context: &Value, turn: Option<&Value>, now: f64) -> Option<Gauge> {
    let at = number_in(context, "at")?;
    let pct = number_in(context, "pct")?;

    if now - at > CONTEXT_STALE_MS {
        return None;
    }

    let compacted = turn
        .and_then(|summary| number_in(summary, "compactedAt"))
        .is_some_and(|when| now - when < COMPACT_SHOWN_MS);

    Some(Gauge {
        pct: percent(pct),
        compacted,
    })
}

/// What the last finished turn did, or none while no turn has finished since the last prompt.
#[must_use]
pub fn receipt_of(turn: &Value) -> Option<Receipt> {
    let started = number_in(turn, "startedAt")?;
    let ended = number_in(turn, "endedAt")?;

    if ended < started {
        return None;
    }

    let count = |key: &str| turn.get(key).and_then(Value::as_u64).unwrap_or(0);

    Some(Receipt {
        ms: ended - started,
        edits: count("edits"),
        errors: count("errors"),
    })
}

/// Whether any tooling marker, given as its age in ms, is young enough to count as running.
#[must_use]
pub fn tooling_running(ages: &[f64]) -> bool {
    ages.iter().any(|age| *age < TOOLING_MAX_MS)
}
