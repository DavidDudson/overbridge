//! `<meta>/progress/<ws>.json`: what a workspace's own checks and reviews found, for the progress bar (`src/progress-facts.ts`).
//!
//! The `markedAt` write that `review mark` makes and the clear that `phase plan` makes are here. A write is best effort, as in TypeScript: the bar is a view, and a mark
//! must not fail because of it. The writers' lock is the same path TypeScript makes a folder at, so a held lock of either kind stops the other.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_fs::{LockPolicy, StateLock, SystemPace};
use serde_json::{Map, Value, json};

const VERSION: i64 = 2;

/// The facts file of `ws`.
pub(super) fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("progress").join(format!("{ws}.json"))
}

/// What the TypeScript parser makes of one field.
enum Field {
    /// Misshapen: dropped.
    Dropped,
    Kept(Value),
}

/// A whole number JavaScript prints as TypeScript wrote it. None for any other number, which this port leaves to TypeScript.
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

/// One check's `okAt` and `failAt`, in that order, when they are numbers. None: a number this port does not print as JavaScript does.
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

    numbers(found, &["at", "findings", "fixed"]).map(|kept| Field::Kept(Value::Object(kept)))
}

/// The facts of `raw` as TypeScript's parser keeps them: misshapen fields dropped one by one. None when a number is not one this port prints
/// the way JavaScript does.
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

/// Add `fixed` to the last panel's fixed count in `ws`'s facts under the writers' lock; a workspace with no panel recorded is left as it is. False when the facts
/// hold a number this port does not print as JavaScript does (nothing is written then, and TypeScript makes the write); a lock or a write that fails is best effort.
pub(super) fn record_fixed(meta: &Path, ws: &str, fixed: u64) -> bool {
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
        let before = review.get("fixed").and_then(Value::as_u64).unwrap_or(0);

        review.insert("fixed".to_owned(), json!(before.saturating_add(fixed)));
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

/// Set `markedAt` in `ws`'s facts under the writers' lock. False when the facts hold a number this port does not print as JavaScript does
/// (nothing is written then, and TypeScript makes the write); a lock that cannot be taken or a file that cannot be written is best effort.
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
