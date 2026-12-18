//! When each PR's CI first went green (port of `src/pr-green.ts`).
//!
//! The PR batch already reads every claimed PR's checks, so it notes the moment here with no new call: the newest check's
//! `completedAt` once every check on the head commit has passed (the observation time when GitHub gave none). Only the
//! first green is kept. The file maps `owner/name#number` to an ISO time; the stats export reads it.

use std::path::Path;

use ob_fs::write_atomic_mode;
use serde_json::{Map, Value};

use crate::checks::{CheckBucket, Context, newest_per_name, row_of};
use crate::time::{iso_text, parse_utc};

/// The file's name under the meta dir.
pub const GREEN_FILE: &str = "pr-green.json";

/// The ISO time `view`'s checks all went green, or none while any is pending, failed or there are none; `observed` (ms)
/// stands in for a missing completion time.
#[must_use]
pub(crate) fn green_at(view: &Value, observed: u64) -> Option<String> {
    let nodes = view.get("statusCheckRollup")?.as_array()?;
    let contexts = newest_per_name(nodes.iter().map(Context::from_node).collect());
    let buckets: Vec<CheckBucket> = contexts
        .iter()
        .map(|context| row_of(context).bucket)
        .collect();
    let all_done = buckets
        .iter()
        .all(|bucket| matches!(bucket, CheckBucket::Pass | CheckBucket::Skipping));
    if !all_done || !buckets.contains(&CheckBucket::Pass) {
        return None;
    }
    let newest = contexts
        .iter()
        .filter_map(|context| context.completed_at.as_deref().and_then(parse_utc))
        .max();

    Some(iso_text(newest.unwrap_or(observed)))
}

/// The recorded first-green times by `owner/name#number`; a missing or odd file reads as empty.
#[must_use]
pub(crate) fn read_greens(file: &Path) -> Map<String, Value> {
    let parsed = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let Some(Value::Object(known)) = parsed else {
        return Map::new();
    };

    known
        .into_iter()
        .filter(|(_, time)| time.as_str().is_some_and(|text| !text.is_empty()))
        .collect()
}

/// Notes the PRs of `repo` (a batch reply, by number) that are green and have no first-green time yet.
///
/// Writes only when one is new. Best effort: a failure to write is not an error of the batch. Returns how many were added.
pub fn record_greens<'a>(
    file: &Path,
    repo: &str,
    prs: impl IntoIterator<Item = (u64, &'a Value)>,
    now: u64,
) -> usize {
    let mut known = read_greens(file);
    let mut added = 0_usize;
    for (number, view) in prs {
        let key = format!("{repo}#{number}");
        if known.contains_key(&key) {
            continue;
        }
        if let Some(time) = green_at(view, now) {
            known.insert(key, Value::from(time));
            added = added.saturating_add(1);
        }
    }
    if added == 0 {
        return 0;
    }
    if let Some(dir) = file.parent()
        && std::fs::create_dir_all(dir).is_err()
    {
        return 0;
    }
    let bytes = serde_json::to_vec(&Value::Object(known)).unwrap_or_default();

    if write_atomic_mode(file, &bytes, 0o600).is_ok() {
        added
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn pass(name: &str, at: &str) -> Value {
        json!({ "name": name, "status": "COMPLETED", "conclusion": "SUCCESS", "completedAt": at })
    }

    fn view(rollup: &[Value]) -> Value {
        json!({ "statusCheckRollup": rollup })
    }

    const OBSERVED: u64 = 1_770_000_000_000;

    #[rstest]
    #[case::newest_completion(
        view(&[pass("a", "2026-01-01T00:00:00Z"), pass("b", "2026-01-01T00:05:00Z")]),
        Some("2026-01-01T00:05:00.000Z")
    )]
    #[case::one_still_running(
        view(&[pass("a", "2026-01-01T00:00:00Z"), json!({ "name": "b", "status": "IN_PROGRESS" })]),
        None
    )]
    #[case::one_failed(
        view(&[pass("a", "2026-01-01T00:00:00Z"), json!({ "name": "b", "status": "COMPLETED", "conclusion": "FAILURE" })]),
        None
    )]
    #[case::no_checks(view(&[]), None)]
    #[case::no_view(Value::Null, None)]
    #[case::observed_time_stands_in(
        view(&[json!({ "name": "a", "status": "COMPLETED", "conclusion": "SUCCESS" })]),
        Some("2026-02-02T00:00:00.000Z")
    )]
    fn green_time(#[case] input: Value, #[case] want: Option<&str>) {
        let observed = parse_utc("2026-02-02T00:00:00Z").unwrap_or(OBSERVED);

        assert_eq!(green_at(&input, observed).as_deref(), want);
    }

    #[test]
    fn only_the_first_green_is_kept() {
        let dir = std::env::temp_dir().join(format!("ob-gh-green-{}", std::process::id()));
        let file = dir.join(GREEN_FILE);
        let first = view(&[pass("a", "2026-01-01T00:00:00Z")]);
        let queued = view(&[json!({ "name": "a", "status": "QUEUED" })]);
        let later = view(&[pass("a", "2026-03-01T00:00:00Z")]);

        assert_eq!(
            record_greens(&file, "o/r", [(1, &first), (2, &queued)], 0),
            1
        );
        assert_eq!(record_greens(&file, "o/r", [(1, &later)], 0), 0);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap_or_default(),
            r#"{"o/r#1":"2026-01-01T00:00:00.000Z"}"#
        );
        drop(std::fs::remove_dir_all(&dir));
    }
}
