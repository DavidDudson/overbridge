//! A finished check's outcome in the workspace's progress facts (`recordCheckOutcome` of the old `src/progress-facts.ts`).

use std::convert::Infallible;
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::{Value, json};

/// The version the readers (`ob-state`, `ob-view`, `ob-work`) accept.
const FACTS_VERSION: u64 = 2;

/// `checks` key of a run: the repo and its redacted command.
pub(crate) fn check_key(repo: &str, redacted_command: &str) -> String {
    format!("{repo}\t{redacted_command}")
}

/// `facts` with the run's `okAt` (passed) or `failAt` (failed) set, the check's other outcome and the other facts kept.
fn with_outcome(facts: &mut Value, key: String, passed: bool, at_ms: u64) {
    if !facts.is_object() {
        *facts = json!({});
    }
    let Some(root) = facts.as_object_mut() else {
        return;
    };
    root.insert("v".to_owned(), json!(FACTS_VERSION));
    let checks = root
        .entry("checks")
        .and_modify(|found| {
            if !found.is_object() {
                *found = json!({});
            }
        })
        .or_insert_with(|| json!({}));
    let Some(checks) = checks.as_object_mut() else {
        return;
    };
    let slot = checks.entry(key).or_insert_with(|| json!({}));
    if !slot.is_object() {
        *slot = json!({});
    }
    if let Some(slot) = slot.as_object_mut() {
        slot.insert(
            (if passed { "okAt" } else { "failAt" }).to_owned(),
            json!(at_ms),
        );
    }
}

/// Record a run (its `check_key`) into `ws`'s facts under the writers' lock. Best effort: the bar is a view and the
/// exit code never depends on it.
pub(crate) fn record_outcome(meta: &Path, ws: &str, key: String, passed: bool, at_ms: u64) {
    let folder = meta.join("progress");
    if std::fs::create_dir_all(&folder).is_err() {
        return;
    }
    drop(update_json(
        &folder.join(format!("{ws}.json")),
        (
            &folder.join(format!("{ws}.json.lock")),
            LockPolicy::default(),
        ),
        &SystemPace,
        || json!({}),
        |facts: &mut Value| -> Result<(), Infallible> {
            with_outcome(facts, key, passed, at_ms);

            Ok(())
        },
    ));
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::first_pass(json!({}), true, json!({"v": 2, "checks": {"r\tjust check": {"okAt": 9}}}))]
    #[case::first_fail(json!({}), false, json!({"v": 2, "checks": {"r\tjust check": {"failAt": 9}}}))]
    #[case::fail_keeps_ok(
        json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1}}}),
        false,
        json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1, "failAt": 9}}})
    )]
    #[case::pass_replaces_ok_and_keeps_others(
        json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1, "failAt": 2}, "r\tlint": {"failAt": 3}}, "review": {"at": 4, "findings": 0}}),
        true,
        json!({"v": 2, "checks": {"r\tjust check": {"okAt": 9, "failAt": 2}, "r\tlint": {"failAt": 3}}, "review": {"at": 4, "findings": 0}})
    )]
    #[case::junk_checks(json!({"checks": "x"}), true, json!({"v": 2, "checks": {"r\tjust check": {"okAt": 9}}}))]
    fn sets_the_outcome(#[case] mut before: Value, #[case] passed: bool, #[case] want: Value) {
        with_outcome(&mut before, check_key("r", "just check"), passed, 9);

        assert_eq!(before, want);
    }

    #[test]
    fn writes_the_file_the_readers_parse() {
        let dir = tempfile::tempdir().unwrap();
        record_outcome(dir.path(), "w", check_key("r", "just check"), false, 5);
        record_outcome(dir.path(), "w", check_key("r", "just check"), true, 7);

        let text = std::fs::read_to_string(dir.path().join("progress/w.json")).unwrap();
        let facts: Value = serde_json::from_str(&text).unwrap();

        assert_eq!(
            facts,
            json!({"v": 2, "checks": {"r\tjust check": {"failAt": 5, "okAt": 7}}})
        );
        assert!(!dir.path().join("progress/w.json.lock").exists());
    }
}
