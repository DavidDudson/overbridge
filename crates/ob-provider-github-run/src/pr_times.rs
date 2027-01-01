//! When each merged PR was opened and merged.
//!
//! Noted from the PR batch with no new call, in a file of `owner/name#number` to `{createdAt, mergedAt}` that the
//! history links read, so a workspace removed before the next online export keeps its times.

use std::path::Path;

use ob_fs::{LockPolicy, StateLock, SystemPace, write_atomic_mode};
use serde_json::{Map, Value};

/// The file's name under the meta dir.
pub const TIMES_FILE: &str = "pr-times.json";

/// Notes `repo`'s merged PRs (times by number) not yet known, writing only when one is new. A write failure is not a
/// batch error. Returns how many were added.
pub fn record_times<'a>(
    file: &Path,
    repo: &str,
    prs: impl IntoIterator<Item = (u64, &'a Value)>,
) -> usize {
    if file
        .parent()
        .is_some_and(|dir| std::fs::create_dir_all(dir).is_err())
    {
        return 0;
    }
    // held until the rename: two repos' batches finish at once, and the later write must not drop the earlier
    let lock = file.with_extension("lock");
    let Ok(_held) = StateLock::acquire(&lock, LockPolicy::default(), &SystemPace) else {
        return 0;
    };
    let mut known = std::fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    let before = known.len();

    for (number, times) in prs {
        known
            .entry(format!("{repo}#{number}"))
            .or_insert_with(|| times.clone());
    }
    let added = known.len().saturating_sub(before);

    if added == 0 {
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
    use serde_json::json;

    use super::*;

    #[test]
    fn the_first_sighting_of_a_merge_is_kept() {
        let dir = std::env::temp_dir().join(format!(
            "ob-provider-github-run-times-{}",
            std::process::id()
        ));
        let file = dir.join(TIMES_FILE);
        let first = json!({ "mergedAt": "2026-01-01T00:00:00Z" });
        let later = json!({ "mergedAt": "2026-03-01T00:00:00Z" });

        assert_eq!(record_times(&file, "o/r", [(1, &first)]), 1);
        assert_eq!(record_times(&file, "o/r", [(1, &later)]), 0);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap_or_default(),
            r#"{"o/r#1":{"mergedAt":"2026-01-01T00:00:00Z"}}"#
        );
        drop(std::fs::remove_dir_all(&dir));
    }
}
