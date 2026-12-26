//! The user's answers to guessed blockers, kept in `<meta>/worklist-guesses.json` and applied to the work list as it is
//! served, so a refresh cannot undo them. Nothing is written to the tracker.

use std::collections::HashSet;
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::{Value, json};

use crate::worklist_board::key_of;

pub const FILE: &str = "worklist-guesses.json";

const LINK: &str = "link";
const NOT_BLOCKED: &str = "not-blocked";

const USAGE: &str = "usage: overbridge worklist guess <blocked> <blocker> link|not-blocked";

/// `worklist guess <blocked> <blocker> link|not-blocked`.
///
/// # Errors
/// The words are wrong, or the answers cannot be read or written.
pub fn run(meta: &Path, args: &[&str]) -> Result<String, String> {
    let &[item, blocker, answer @ (LINK | NOT_BLOCKED)] = args else {
        return Err(USAGE.to_owned());
    };

    std::fs::create_dir_all(meta).map_err(|err| err.to_string())?;
    update_json(
        &meta.join(FILE),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({}),
        |held: &mut Value| {
            let Some(all) = held.as_object_mut() else {
                return Err(std::io::Error::other(format!("{FILE} is not an object")));
            };
            let row = all.entry(item).or_insert_with(|| json!({}));
            let Some(row) = row.as_object_mut() else {
                return Err(std::io::Error::other(format!(
                    "{FILE}: {item} is not an object"
                )));
            };

            row.insert(blocker.to_owned(), json!(answer));

            Ok(())
        },
    )
    .map_err(|err| format!("could not save the answer: {err}"))?;

    Ok(String::new())
}

/// The answers held under `meta`; none when the file is absent or does not read.
#[must_use]
pub fn read(meta: &Path) -> Value {
    std::fs::read(meta.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or(Value::Null)
}

fn key(row: &Value) -> String {
    let text = |name: &str| row.get(name).and_then(Value::as_str).unwrap_or("");

    key_of(text("repo"), text("id"))
}

/// One row with its answers: a confirmed blocker that is listed blocks the row, and an answered guess is gone.
fn answered(mut row: Value, answers: &Value, listed: &HashSet<String>) -> Value {
    let own = key(&row);
    let Some(answers) = answers.get(&own).and_then(Value::as_object) else {
        return row;
    };
    let Some(fields) = row.as_object_mut() else {
        return row;
    };

    if let Some(Value::Array(guesses)) = fields.get_mut("guesses") {
        guesses.retain(|guess| {
            guess
                .get("id")
                .and_then(Value::as_str)
                .is_none_or(|id| !answers.contains_key(id))
        });
    }

    let confirmed = answers
        .iter()
        .filter(|(id, answer)| answer.as_str() == Some(LINK) && listed.contains(id.as_str()))
        .map(|(id, _)| json!(id));

    if let Value::Array(blockers) = fields.entry("blockedBy").or_insert_with(|| json!([])) {
        for id in confirmed {
            if !blockers.contains(&id) {
                blockers.push(id);
            }
        }
    }

    row
}

/// The work list `doc` with `answers` applied.
#[must_use]
pub fn apply(doc: &Value, answers: &Value) -> Value {
    let mut doc = doc.clone();
    let Some(Value::Array(rows)) = doc.get_mut("rows") else {
        return doc;
    };
    let listed: HashSet<String> = rows.iter().map(key).collect();

    *rows = std::mem::take(rows)
        .into_iter()
        .map(|row| answered(row, answers, &listed))
        .collect();

    doc
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn doc() -> Value {
        json!({"rows": [
            {"repo": "app", "id": "1", "blockedBy": [], "guesses": [{"id": "app#2", "quote": "after #2"}]},
            {"repo": "app", "id": "2", "blockedBy": []},
        ]})
    }

    #[rstest]
    #[case::unanswered(json!(null), json!([]), json!([{"id": "app#2", "quote": "after #2"}]))]
    #[case::linked(json!({"app#1": {"app#2": "link"}}), json!(["app#2"]), json!([]))]
    #[case::dismissed(json!({"app#1": {"app#2": "not-blocked"}}), json!([]), json!([]))]
    #[case::unlisted_blocker(
        json!({"app#1": {"app#9": "link"}}),
        json!([]),
        json!([{"id": "app#2", "quote": "after #2"}])
    )]
    fn answers_change_the_served_row(
        #[case] answers: Value,
        #[case] blocked_by: Value,
        #[case] guesses: Value,
    ) {
        let out = apply(&doc(), &answers);

        assert_eq!(
            (&out["rows"][0]["blockedBy"], &out["rows"][0]["guesses"]),
            (&blocked_by, &guesses)
        );
    }

    #[test]
    fn an_answer_is_saved_beside_the_others() {
        let dir = tempfile::tempdir().unwrap();

        run(dir.path(), &["app#1", "app#2", "link"]).unwrap();
        run(dir.path(), &["app#1", "app#3", "not-blocked"]).unwrap();

        assert_eq!(
            read(dir.path()),
            json!({"app#1": {"app#2": "link", "app#3": "not-blocked"}})
        );
        assert_eq!(
            run(dir.path(), &["app#1", "app#2", "maybe"]),
            Err(USAGE.to_owned())
        );
    }
}
