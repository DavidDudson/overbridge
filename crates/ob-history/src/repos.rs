//! Check time by repo (`summarizeRepos`, `src/history.ts`) and the commands view (`commandRows`, `src/history-report.ts`).

use serde_json::Value;

use crate::record::Record;

/// `summarizeRepos(records)` over every workspace's records in the window, as a JSON array.
#[must_use]
pub fn summarize(_records: &[&Record]) -> Value {
    Value::Null
}

/// `commandRows(dashboard)` from the merged summary's JSON (`Summary::to_json`), as a JSON array.
#[must_use]
pub fn command_rows(_dashboard: &Value) -> Value {
    Value::Null
}
