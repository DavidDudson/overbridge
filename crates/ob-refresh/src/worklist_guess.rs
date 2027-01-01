//! The user's answers to guessed blockers, kept in `<meta>/worklist-guesses.json`.
//!
//! They are applied to the work list as it is served, so a refresh cannot undo them. A confirmed blocker is first written
//! to the tracker; "not blocked" never is.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use serde_json::{Value, json};

use crate::worklist_board::{Runner, key_of};
use crate::worklist_link::{self, End, LinkError, LinkProviders};

pub const FILE: &str = "worklist-guesses.json";

const LINK: &str = "link";
const NOT_BLOCKED: &str = "not-blocked";

const USAGE: &str = "usage: overbridge worklist guess <blocked> <blocker> link|not-blocked [<blocked-url> <blocker-url>]";

#[derive(Debug, thiserror::Error)]
pub enum GuessError {
    #[error("{USAGE}")]
    Usage,
    #[error("only the user answers a guessed blocker, in the window")]
    Agent,
    #[error(transparent)]
    Link(#[from] LinkError),
    #[error("could not save the answer: {0}")]
    Folder(#[from] std::io::Error),
    #[error("could not save the answer: {0}")]
    Save(#[from] UpdateError<std::io::Error>),
}

/// `worklist guess <blocked> <blocker> link|not-blocked [<blocked-url> <blocker-url>]`. The answer is the user's, so an
/// agent is refused. A link the tracker does not take is not saved.
///
/// # Errors
/// The words are wrong, the caller is an agent, the tracker does not take the link, or the answers cannot be written.
pub fn run(
    meta: &Path,
    args: &[&str],
    under_agent: bool,
    (providers, runner): (LinkProviders, &dyn Runner),
) -> Result<String, GuessError> {
    let (item, blocker, answer, urls) = match *args {
        [item, blocker, answer @ (LINK | NOT_BLOCKED)] => (item, blocker, answer, None),
        [item, blocker, answer @ (LINK | NOT_BLOCKED), from, to] => {
            (item, blocker, answer, Some((from, to)))
        }
        _ => return Err(GuessError::Usage),
    };
    if under_agent {
        return Err(GuessError::Agent);
    }
    if answer == LINK {
        worklist_link::link(
            providers,
            runner,
            End {
                key: item,
                url: urls.map(|(url, _)| url),
            },
            End {
                key: blocker,
                url: urls.map(|(_, url)| url),
            },
        )?;
    }

    save(meta, item, blocker, answer == LINK)?;

    Ok(String::new())
}

/// Keep the answer under `meta`, beside the others.
///
/// # Errors
/// The answers cannot be written.
pub fn save(meta: &Path, item: &str, blocker: &str, link: bool) -> Result<(), GuessError> {
    let answer = if link { LINK } else { NOT_BLOCKED };

    std::fs::create_dir_all(meta)?;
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
    )?;

    Ok(())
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

/// The answers by the key each row is served under now: an item joined into a ticket answers as the ticket.
fn current(
    answers: &Value,
    aliases: &HashMap<String, String>,
) -> HashMap<String, Vec<(String, bool)>> {
    let now = |key: &str| aliases.get(key).map_or(key, String::as_str).to_owned();

    answers
        .as_object()
        .into_iter()
        .flatten()
        .flat_map(|(item, held)| {
            held.as_object()
                .into_iter()
                .flatten()
                .map(move |(blocker, answer)| (item, blocker, answer.as_str() == Some(LINK)))
        })
        .fold(HashMap::new(), |mut all, (item, blocker, link)| {
            all.entry(now(item)).or_default().push((now(blocker), link));

            all
        })
}

/// Each joined issue with the key of the row it was joined into.
fn aliases(rows: &[Value]) -> HashMap<String, String> {
    rows.iter()
        .flat_map(|row| {
            row.get("links")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|link| link.get("kind").and_then(Value::as_str) == Some("issue"))
                .filter_map(|link| link.get("id").and_then(Value::as_str))
                .map(|id| (id.to_owned(), key(row)))
        })
        .collect()
}

/// One row with its answers: a confirmed blocker that is listed blocks the row, and an answered guess is gone.
fn answered(
    mut row: Value,
    answers: &HashMap<String, Vec<(String, bool)>>,
    aliases: &HashMap<String, String>,
    listed: &HashSet<String>,
) -> Value {
    let Some(answers) = answers.get(&key(&row)) else {
        return row;
    };
    let Some(fields) = row.as_object_mut() else {
        return row;
    };

    if let Some(Value::Array(guesses)) = fields.get_mut("guesses") {
        guesses.retain(|guess| {
            guess.get("id").and_then(Value::as_str).is_none_or(|id| {
                let id = aliases.get(id).map_or(id, String::as_str);

                !answers.iter().any(|(blocker, _)| blocker == id)
            })
        });
    }

    let confirmed = answers
        .iter()
        .filter(|(id, link)| *link && listed.contains(id))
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
    let aliases = aliases(rows);
    let answers = current(answers, &aliases);

    *rows = std::mem::take(rows)
        .into_iter()
        .map(|row| answered(row, &answers, &aliases, &listed))
        .collect();

    doc
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::worklist_board::Out;

    /// A tracker that takes nothing, so "not blocked" must not reach it.
    struct Down;

    impl Runner for Down {
        fn run(&self, _: &[String]) -> Out {
            Out {
                ok: false,
                stdout: String::new(),
                stderr: "down".to_owned(),
            }
        }
    }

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
    fn an_answer_follows_an_item_into_its_ticket() {
        let joined = json!({"rows": [
            {"repo": "ENG", "id": "ENG-1", "links": [{"kind": "issue", "id": "app#5"}]},
            {"repo": "ENG", "id": "ENG-2", "blockedBy": []},
        ]});

        let out = apply(&joined, &json!({"ENG-2": {"app#5": "link"}}));

        assert_eq!(out["rows"][1]["blockedBy"], json!(["ENG-1"]));
    }

    #[test]
    fn an_answer_is_saved_beside_the_others() {
        let dir = tempfile::tempdir().unwrap();

        let ask = |args: &[&str], agent| run(dir.path(), args, agent, (&[], &Down));

        ask(&["ENG-1", "ENG-2", "not-blocked"], false).unwrap();
        ask(&["app#1", "app#3", "not-blocked"], false).unwrap();
        let refused = [
            ask(&["app#1", "app#2", "maybe"], false),
            ask(&["app#1", "app#2", "not-blocked"], true),
            ask(&["ENG-1", "ENG-3", "link"], false),
        ];

        assert_eq!(
            read(dir.path()),
            json!({"ENG-1": {"ENG-2": "not-blocked"}, "app#1": {"app#3": "not-blocked"}})
        );
        assert!(matches!(
            refused,
            [
                Err(GuessError::Usage),
                Err(GuessError::Agent),
                Err(GuessError::Link(_))
            ]
        ));
    }
}
