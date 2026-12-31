//! What the user says themselves: review comments stored as findings, and their keep or drop of a held one.

use std::path::Path;

use serde_json::json;

use crate::dispose::dispose;
use crate::ids::bot_id;
use crate::js;
use crate::record::{Disposition, Finding, commit_sha};
use crate::store::Store;
use crate::summary::summary_of;

/// The findings store could not be written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(String);

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for StoreError {}

/// A comment the user wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    /// Empty for a comment on no file.
    pub file: String,
    /// 0 for a comment on no line.
    pub line: u64,
    pub body: String,
    /// The commit whose lines `line` counts.
    pub sha: Option<String>,
    pub repo: Option<String>,
    pub pr: Option<u64>,
}

fn finding(note: &Note, ws: &str, now: u64) -> Finding {
    let body = js::trim(&note.body);
    let sha = note.sha.as_deref().and_then(commit_sha);
    // the same words at a later commit are a new finding, so the older decision does not answer it
    let said = format!("{}\0{body}", sha.as_deref().unwrap_or_default());

    Finding {
        kind: "finding",
        id: bot_id("human", "user", &note.file, &note.line.to_string(), &said),
        at: now,
        ws: ws.to_owned(),
        source: "human",
        reviewer: "user".to_owned(),
        file: note.file.clone(),
        line: note.line,
        severity: "unrated",
        category: String::new(),
        summary: summary_of(body),
        recommendation: body.to_owned(),
        pr: note.pr,
        repo: note.repo.clone(),
        thread: None,
        dedupe_key: None,
        sha,
        bug: None,
        proof: None,
    }
}

/// Stores each note once and gives their ids, in order.
///
/// # Errors
/// The store cannot be written.
pub fn record_notes(
    meta: &Path,
    ws: &str,
    now: u64,
    notes: &[Note],
) -> Result<Vec<String>, StoreError> {
    let found: Vec<Finding> = notes.iter().map(|note| finding(note, ws, now)).collect();
    let ids = found.iter().map(|each| each.id.clone()).collect();

    Store::new(meta)
        .append_findings(ws, found)
        .map_err(|failure| StoreError(failure.0))?;

    Ok(ids)
}

/// Records the user keeping (`true`) or dropping each held finding.
///
/// # Errors
/// The store cannot be written.
pub fn record_decisions(
    meta: &Path,
    ws: &str,
    now: u64,
    decided: &[(String, bool)],
) -> Result<(), StoreError> {
    let lines: Vec<Disposition> = decided
        .iter()
        .map(|(id, keep)| Disposition {
            kind: "disposition",
            at: now,
            ws: ws.to_owned(),
            id: id.clone(),
            outcome: if *keep { "actioned" } else { "not-actioned" },
            note: format!(
                "{} the held review",
                if *keep { "kept in" } else { "dropped from" }
            ),
            by: "user",
            fix: None,
            duplicate_of: None,
            reason: (!*keep).then_some("user-dropped"),
            fix_sha: None,
        })
        .collect();

    Store::new(meta)
        .append(ws, &lines)
        .map_err(|failure| StoreError(failure.0))
}

/// Records the user marking the finding `id` actioned (`true`) or dismissing it.
///
/// # Errors
/// No workspace stores the finding, or the store cannot be written.
pub fn decide(meta: &Path, ws: &str, now: u64, id: &str, actioned: bool) -> Result<(), StoreError> {
    let item = if actioned {
        json!({"id": id, "outcome": "actioned", "note": "marked actioned by the user"})
    } else {
        json!({"id": id, "outcome": "not-actioned", "reason": "user-dropped", "note": "dismissed by the user"})
    };

    dispose(&[item], ws, now, "user", &Store::new(meta))
        .map(drop)
        .map_err(|failure| StoreError(failure.0))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::Value;

    use super::*;

    fn note(sha: &str) -> Note {
        Note {
            file: "a.rs".to_owned(),
            line: 3,
            body: " handle the empty list ".to_owned(),
            sha: Some(sha.to_owned()),
            repo: Some("app".to_owned()),
            pr: None,
        }
    }

    fn stored(meta: &Path) -> Vec<Value> {
        ob_fs::read::<Value>(&meta.join("findings").join("w.jsonl"))
            .expect("a findings file")
            .collect()
    }

    #[test]
    fn a_note_is_stored_once_per_commit_as_a_human_finding() {
        let meta = tempfile::tempdir().expect("a folder");
        let record = |sha: &str| record_notes(meta.path(), "w", 7, &[note(sha)]).expect("stored");
        let first = record("abcdef1");

        assert_eq!(record("abcdef1"), first);
        assert_ne!(record("abcdef2"), first);
        let lines = stored(meta.path());
        assert_eq!(lines.len(), 2);
        assert_eq!(
            (
                &lines[0]["source"],
                &lines[0]["line"],
                &lines[0]["sha"],
                &lines[0]["recommendation"]
            ),
            (
                &json!("human"),
                &json!(3),
                &json!("abcdef1"),
                &json!("handle the empty list")
            )
        );
    }

    #[test]
    fn a_user_decision_is_the_findings_newest_and_an_unknown_id_is_refused() {
        let meta = tempfile::tempdir().expect("a folder");
        let ids = record_notes(meta.path(), "w", 7, &[note("abcdef1")]).expect("stored");

        decide(meta.path(), "w", 8, &ids[0], false).expect("dismissed");
        assert!(decide(meta.path(), "w", 9, "nope", true).is_err());

        let last = stored(meta.path()).pop().expect("a line");
        assert_eq!(
            (&last["outcome"], &last["by"], &last["reason"]),
            (
                &json!("not-actioned"),
                &json!("user"),
                &json!("user-dropped")
            )
        );
    }

    #[test]
    fn a_held_decision_names_the_user_and_why_a_drop_was_one() {
        let meta = tempfile::tempdir().expect("a folder");
        let decided = [("k".to_owned(), true), ("d".to_owned(), false)];

        record_decisions(meta.path(), "w", 7, &decided).expect("stored");

        let said: Vec<_> = stored(meta.path())
            .iter()
            .map(|line| {
                (
                    line["outcome"].clone(),
                    line["by"].clone(),
                    line["reason"].clone(),
                )
            })
            .collect();
        assert_eq!(
            said,
            vec![
                (json!("actioned"), json!("user"), Value::Null),
                (json!("not-actioned"), json!("user"), json!("user-dropped")),
            ]
        );
    }
}
