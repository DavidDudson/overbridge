//! `<meta>/progress/<ws>.json`: what a workspace's checks and reviews found, for the progress bar.
//!
//! Holds `review mark`'s `markedAt` write and `phase plan`'s clear. Writes are best effort, so a mark never
//! fails on the bar.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_fs::{LockPolicy, StateLock, SystemPace};
use serde_json::{Map, Value, json};

const VERSION: i64 = 2;

/// The facts file of `ws`.
pub(super) fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("progress").join(format!("{ws}.json"))
}

/// What parsing makes of one field.
enum Field {
    /// Misshapen: dropped.
    Dropped,
    Kept(Value),
}

/// A whole number as JavaScript prints it. None for any other number.
fn whole(value: &Value) -> Option<Value> {
    value
        .as_i64()
        .filter(|number| number.unsigned_abs() < (1 << 53))
        .map(|_| value.clone())
}

fn numbers(raw: &Map<String, Value>, keys: &[&str]) -> Option<Map<String, Value>> {
    let mut found = Map::new();

    for key in keys {
        if let Some(number) = raw.get(*key).filter(|value| value.is_number()) {
            found.insert((*key).to_owned(), whole(number)?);
        }
    }

    Some(found)
}

/// One check's numeric `okAt` and `failAt`, in that order. None: a number that does not print as JavaScript prints it.
fn outcome(raw: &Value) -> Option<Field> {
    let Some(raw) = raw.as_object() else {
        return Some(Field::Dropped);
    };

    numbers(raw, &["okAt", "failAt"]).map(|found| Field::Kept(Value::Object(found)))
}

fn checks(raw: &Map<String, Value>) -> Option<Field> {
    let Some(found) = raw
        .get("checks")
        .and_then(Value::as_object)
        .filter(|_| raw.get("v") == Some(&json!(VERSION)))
    else {
        return Some(Field::Dropped);
    };
    let mut kept = Map::new();

    for (group, one) in found {
        if let Field::Kept(value) = outcome(one)? {
            kept.insert(group.clone(), value);
        }
    }

    Some(Field::Kept(Value::Object(kept)))
}

fn review(raw: &Map<String, Value>) -> Option<Field> {
    let Some(found) = raw.get("review").and_then(Value::as_object) else {
        return Some(Field::Dropped);
    };
    let has = |key: &str| found.get(key).is_some_and(Value::is_number);

    if !(has("at") && has("findings")) {
        return Some(Field::Dropped);
    }

    numbers(found, &["at", "findings", "fixed", "skipped"]).map(|mut kept| {
        for key in ["fixedIds", "skippedIds"] {
            if let Some(ids) = found.get(key).filter(|value| value.is_array()) {
                kept.insert(key.to_owned(), ids.clone());
            }
        }
        Field::Kept(Value::Object(kept))
    })
}

/// The facts of `raw`, dropping misshapen fields singly. None when a number does not print as JavaScript prints it.
fn parsed(raw: &Value) -> Option<Map<String, Value>> {
    let mut facts = Map::new();
    let Some(raw) = raw.as_object() else {
        return Some(facts);
    };

    for (key, kept) in [("checks", checks(raw)?), ("review", review(raw)?)] {
        if let Field::Kept(value) = kept {
            facts.insert(key.to_owned(), value);
        }
    }

    if let Some(number) = raw.get("markedAt").filter(|value| value.is_number()) {
        facts.insert("markedAt".to_owned(), whole(number)?);
    }
    for key in ["steps", "refused"] {
        if let Some(value) = raw.get(key) {
            facts.insert(key.to_owned(), value.clone());
        }
    }

    Some(facts)
}

/// Forget `ws`'s facts under the writers' lock, so new work does not inherit the last item's checks and reviews. Best effort.
pub(crate) fn clear(meta: &Path, ws: &str) {
    let file = path(meta, ws);
    let lock = PathBuf::from(format!("{}.lock", file.display()));

    if let Some(dir) = file.parent() {
        drop(std::fs::create_dir_all(dir));
    }
    let Ok(held) = StateLock::acquire(&lock, lock_policy(), &SystemPace) else {
        return;
    };

    drop(ob_fs::write_atomic_mode(
        &file,
        format!("{}\n", json!({ "v": VERSION })).as_bytes(),
        0o600,
    ));
    drop(held);
}

const fn lock_policy() -> LockPolicy {
    LockPolicy::new(
        Duration::from_secs(2),
        Duration::from_secs(10),
        Duration::from_millis(10),
    )
}

/// Count the ids in `ids` the panel's `<outcome>Ids` does not hold yet into its `<outcome>` count, and take them out of
/// `other`'s, so the newest outcome wins.
fn settle(review: &mut Map<String, Value>, outcome: &str, other: &str, ids: &BTreeSet<&str>) {
    if ids.is_empty() {
        return;
    }
    recount(review, outcome, |held| {
        held.extend(ids.iter().map(|id| (*id).to_owned()));
    });
    recount(review, other, |held| {
        held.retain(|id| !ids.contains(id.as_str()));
    });
}

/// Apply `change` to the `<outcome>Ids` list and move the `<outcome>` count by as many ids as the list gained or lost.
fn recount(
    review: &mut Map<String, Value>,
    outcome: &str,
    change: impl FnOnce(&mut BTreeSet<String>),
) {
    let list = format!("{outcome}Ids");
    let mut held: BTreeSet<String> =
        review
            .get(&list)
            .and_then(Value::as_array)
            .map_or_default(|found| {
                found
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            });
    let before = review.get(outcome).and_then(Value::as_u64).unwrap_or(0);
    let listed = held.len();

    change(&mut held);
    if held.len() == listed {
        return;
    }
    let count = before
        .saturating_add(u64::try_from(held.len()).unwrap_or(0))
        .saturating_sub(u64::try_from(listed).unwrap_or(0));

    review.insert(outcome.to_owned(), json!(count));
    review.insert(list, json!(held));
}

/// Add the newly fixed and skipped finding ids to the last panel's counts in `ws`'s facts under the writers' lock;
/// no recorded panel, no change.
///
/// False (nothing written) when a number does not print as JavaScript prints it; a failed lock or write is best
/// effort.
pub(super) fn record_settled(
    meta: &Path,
    ws: &str,
    fixed: &BTreeSet<&str>,
    skipped: &BTreeSet<&str>,
) -> bool {
    if fixed.is_empty() && skipped.is_empty() {
        return true;
    }
    let file = path(meta, ws);
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let Ok(held) = StateLock::acquire(&lock, lock_policy(), &SystemPace) else {
        return true;
    };
    let raw = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let facts = raw.as_ref().map_or_else(|| Some(Map::new()), parsed);
    let known = facts.is_some();

    if let Some(mut facts) = facts
        && let Some(Value::Object(review)) = facts.get_mut("review")
    {
        settle(review, "fixed", "skipped", fixed);
        settle(review, "skipped", "fixed", skipped);
        facts.insert("v".to_owned(), json!(VERSION));

        drop(ob_fs::write_atomic_mode(
            &file,
            format!("{}\n", Value::Object(facts)).as_bytes(),
            0o600,
        ));
    }
    drop(held);

    known
}

/// Set `markedAt` in `ws`'s facts under the writers' lock. False (nothing written) when a number does not print as JavaScript prints it;
/// a failed lock or write is best effort.
pub(super) fn record_marked(meta: &Path, ws: &str, at_ms: u64) -> bool {
    let file = path(meta, ws);
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let Ok(held) = StateLock::acquire(&lock, lock_policy(), &SystemPace) else {
        return true;
    };
    let raw = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let facts = raw.as_ref().map_or_else(|| Some(Map::new()), parsed);
    let known = facts.is_some();

    if let Some(mut facts) = facts {
        facts.insert("markedAt".to_owned(), json!(at_ms));
        facts.insert("v".to_owned(), json!(VERSION));

        drop(ob_fs::write_atomic_mode(
            &file,
            format!("{}\n", Value::Object(facts)).as_bytes(),
            0o600,
        ));
    }
    drop(held);

    known
}

/// Set the review fact of `ws` under the writers' lock (`recordReviewFindings`): a panel ran at `at_ms` and kept `findings` to fix. Same contract as `record_marked`.
pub(super) fn record_review(meta: &Path, ws: &str, findings: u64, at_ms: u64) -> bool {
    let file = path(meta, ws);
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let Ok(held) = StateLock::acquire(&lock, lock_policy(), &SystemPace) else {
        return true;
    };
    let raw = std::fs::read_to_string(&file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let facts = raw.as_ref().map_or_else(|| Some(Map::new()), parsed);
    let known = facts.is_some();

    if let Some(mut facts) = facts {
        facts.insert(
            "review".to_owned(),
            json!({ "at": at_ms, "findings": findings }),
        );
        facts.insert("v".to_owned(), json!(VERSION));

        drop(ob_fs::write_atomic_mode(
            &file,
            format!("{}\n", Value::Object(facts)).as_bytes(),
            0o600,
        ));
    }
    drop(held);

    known
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rewrite_keeps_the_refused_checks() {
        let raw = json!({ "v": VERSION, "refused": { "app\tnx run-many -t lint": 5 } });

        assert_eq!(
            parsed(&raw).and_then(|facts| facts.get("refused").cloned()),
            Some(json!({ "app\tnx run-many -t lint": 5 }))
        );
    }

    #[test]
    fn a_re_recorded_finding_counts_once_under_its_newest_outcome() {
        let mut review = Map::new();
        settle(&mut review, "fixed", "skipped", &BTreeSet::from(["a", "b"]));
        settle(&mut review, "skipped", "fixed", &BTreeSet::from(["a"]));

        assert_eq!(
            Value::Object(review),
            json!({ "fixed": 1, "fixedIds": ["b"], "skipped": 1, "skippedIds": ["a"] })
        );
    }
}
