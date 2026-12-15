//! Check queue pressure (`src/check-pressure.ts`).

use serde_json::Value;

use crate::record::WsRecords;

/// `checkPressure(runSpans of every workspace, { maxParallel, hourOf })`; `hour_offset_minutes` shifts UTC to the local hour.
#[must_use]
pub fn compute(
    _within: &[WsRecords<'_>],
    _max_parallel: Option<f64>,
    _hour_offset_minutes: f64,
) -> Value {
    Value::Null
}
