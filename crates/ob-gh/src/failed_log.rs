//! What a PR's checks say and the failing step output of the failed ones, shared by `ci logs`, `pr checks` and obd.

use serde_json::Value;

use crate::{Context, bucket_of, newest_per_name, row_of};
use ob_forge::{CheckRow, CiRuns, DEFAULT_TAIL, Fetched, LogError, LogTarget, render_failed};

/// A PR view's rows (newest run per check) and staleness notes. While GitHub's PR head is not `local_head`, a
/// pending row says so, so a poll for no pending rows keeps waiting.
#[must_use]
pub(crate) fn check_report(view: &Value, local_head: &str) -> (Vec<CheckRow>, Vec<String>) {
    let contexts: Vec<Context> = view
        .get("statusCheckRollup")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |nodes| {
            nodes.iter().map(Context::from_node).collect()
        });
    let mut rows: Vec<CheckRow> = newest_per_name(contexts).iter().map(row_of).collect();
    let mut notes = Vec::new();

    if let Some(remote) = view.get("headRefOid").and_then(Value::as_str)
        && remote != local_head
    {
        let name = format!(
            "GitHub's head {} is not local HEAD {}. Push it, or wait for the next read",
            short(remote),
            short(local_head)
        );

        rows.push(CheckRow {
            bucket: bucket_of("PENDING"),
            state: "PENDING".to_owned(),
            link: view
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            name: name.clone(),
        });
        notes.push(name);
    }

    (rows, notes)
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// The failing step output of the PR's `view`, for a CI failure's task.
#[must_use]
pub fn failed_log(
    view: &Value,
    pr: u64,
    runs: CiRuns,
    fetch: &dyn Fn(&LogTarget) -> Result<Fetched, LogError>,
) -> String {
    let head = view.get("headRefOid").and_then(Value::as_str);
    let (rows, _) = check_report(view, head.unwrap_or_default());

    render_failed(&rows, pr, DEFAULT_TAIL, runs, fetch).0
}
