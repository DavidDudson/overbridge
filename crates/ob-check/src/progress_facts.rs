//! A check's outcome (`okAt` or `failAt`) or its refusal (`refused`) in the workspace's progress facts.

use std::convert::Infallible;
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::{Map, Value, json};

/// The version the readers (`ob-state`, `ob-view`, `ob-work`) accept.
const FACTS_VERSION: u64 = 2;

/// `checks` key of a run: the repo and its redacted command.
pub(crate) fn check_key(repo: &str, redacted_command: &str) -> String {
    format!("{repo}\t{redacted_command}")
}

/// The map under `name` in versioned `facts`, made when missing or not a map.
fn section<'a>(facts: &'a mut Value, name: &str) -> Option<&'a mut Map<String, Value>> {
    if !facts.is_object() {
        *facts = json!({});
    }
    let root = facts.as_object_mut()?;
    root.insert("v".to_owned(), json!(FACTS_VERSION));
    let found = root.entry(name).or_insert_with(|| json!({}));
    if !found.is_object() {
        *found = json!({});
    }

    found.as_object_mut()
}

/// `facts` with the run's `okAt` (passed) or `failAt` (failed) set, the check's other outcome and the other facts kept.
fn with_outcome(facts: &mut Value, key: String, passed: bool, at_ms: u64) {
    let Some(checks) = section(facts, "checks") else {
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

/// `facts` with the command refused as too broad at `at_ms`.
fn with_refusal(facts: &mut Value, key: String, at_ms: u64) {
    if let Some(refused) = section(facts, "refused") {
        refused.insert(key, json!(at_ms));
    }
}

/// Record a run (its `check_key`) into `ws`'s facts.
pub(crate) fn record_outcome(meta: &Path, ws: &str, key: String, passed: bool, at_ms: u64) {
    update(meta, ws, |facts| with_outcome(facts, key, passed, at_ms));
}

/// Record a refused command (its `check_key`) into `ws`'s facts.
pub(crate) fn record_refusal(meta: &Path, ws: &str, key: String, at_ms: u64) {
    update(meta, ws, |facts| with_refusal(facts, key, at_ms));
}

/// Change `ws`'s facts under the writers' lock. Best effort: the bar is a view and the exit code never depends on it.
fn update(meta: &Path, ws: &str, change: impl FnOnce(&mut Value)) {
    let mut change = Some(change);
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
            if let Some(change) = change.take() {
                change(facts);
            }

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
    fn a_refusal_is_kept_apart_from_the_runs() {
        let mut facts = json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1}}, "refused": "x"});

        with_refusal(&mut facts, check_key("r", "nx run-many -t lint"), 9);

        assert_eq!(
            facts,
            json!({"v": 2, "checks": {"r\tjust check": {"okAt": 1}}, "refused": {"r\tnx run-many -t lint": 9}})
        );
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
