//! Usage, machine and limits views (`src/usage-series.ts`, `src/usage-stats.ts`).

use std::path::Path;

use serde_json::Value;

use crate::record::{LimitSample, MachineSample, UsageSample};

/// Every workspace's samples, the machine's and Claude's limits (`readSeries`).
#[derive(Debug, Clone, Default)]
pub struct Series {
    pub workspaces: Vec<(String, Vec<UsageSample>)>,
    pub machine: Vec<MachineSample>,
    pub limits: Vec<LimitSample>,
}

/// Read the usage store at `dir` (`<meta>/usage-history`).
#[must_use]
pub fn read(_dir: &Path) -> Series {
    Series::default()
}

/// `usageRows(series, from, to, gapMs)` as a JSON array.
#[must_use]
pub fn usage_rows(_series: &Series, _from: f64, _to: f64, _gap_ms: f64) -> Value {
    Value::Null
}

/// `machineView`: none before the first sample.
#[must_use]
pub fn machine_view(_series: &Series, _from: f64, _to: f64, _gap_ms: f64) -> Option<Value> {
    None
}

/// `limitsView` (always present, as the TypeScript builds it); `working_hours` is the deps file's object.
#[must_use]
pub fn limits_view(
    _series: &Series,
    _from: f64,
    _to: f64,
    _gap_ms: f64,
    _working_hours: Option<&Value>,
) -> Value {
    Value::Null
}
