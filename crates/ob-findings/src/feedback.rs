//! The findings of one workspace as a list panel shows them: each with where it was found and what became of it.

use std::path::Path;

use serde_json::Value;

use crate::fields::{Object, at, text};
use crate::proof;
use crate::resolve::{Resolved, resolve};
use crate::store::Store;

/// What became of a finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Undecided, or waiting on a person.
    Open {
        reason: Option<String>,
    },
    /// `sha` is the commit that fixed it, when one is recorded.
    Fixed {
        sha: Option<String>,
    },
    Skipped {
        reason: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    /// Epoch ms of the first sighting.
    pub at: u64,
    pub source: String,
    pub reviewer: String,
    pub severity: String,
    pub file: String,
    /// Zero for a finding about no line.
    pub line: u64,
    pub summary: String,
    /// The reviewer's full text: the problem and what to do about it.
    pub detail: String,
    /// The category triage gave it, else the one the reviewer stated; empty with neither.
    pub category: String,
    /// What triage recommends.
    pub recommend: Option<String>,
    pub repo: Option<String>,
    /// The commit it was found in.
    pub sha: Option<String>,
    pub outcome: Outcome,
}

fn owned(record: &Object, key: &str) -> Option<String> {
    text(record, key)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

fn outcome(decision: Option<&Object>) -> Outcome {
    let Some(decision) = decision else {
        return Outcome::Open { reason: None };
    };
    let code = owned(decision, "reason");
    let reason = owned(decision, "note").or_else(|| code.clone());

    match (text(decision, "outcome"), code.as_deref()) {
        (Some("actioned"), _) => Outcome::Fixed {
            sha: owned(decision, "fixSha"),
        },
        (_, Some("needs-human")) => Outcome::Open { reason },
        _ => Outcome::Skipped { reason },
    }
}

fn item(found: &Resolved) -> Option<Item> {
    let record = &found.record;
    let shown = |key: &str| owned(record, key).unwrap_or_default();

    Some(Item {
        id: owned(record, "id")?,
        at: record.get("at").and_then(Value::as_u64).unwrap_or_default(),
        source: shown("source"),
        reviewer: shown("reviewer"),
        severity: shown("severity"),
        file: shown("file"),
        line: record
            .get("line")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        summary: shown("summary"),
        detail: std::iter::once(shown("recommendation"))
            .chain(proof::beside(record, &shown("recommendation")))
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n"),
        category: owned(record, "triageCategory").unwrap_or_else(|| shown("category")),
        recommend: owned(record, "recommend"),
        repo: owned(record, "repo"),
        sha: owned(record, "sha"),
        outcome: outcome(found.disposition.as_ref()),
    })
}

/// Every finding any run stored for `ws`, oldest first.
#[must_use]
pub fn read(meta: &Path, ws: &str) -> Vec<Item> {
    fold(Store::new(meta).read(ws))
}

/// The findings of stored `records`, oldest first; a record that is no object is skipped.
#[must_use]
pub fn items(records: &[Value]) -> Vec<Item> {
    fold(
        records
            .iter()
            .filter_map(Value::as_object)
            .cloned()
            .collect(),
    )
}

/// The stored records of `ws`, for a caller that folds them itself.
#[must_use]
pub fn records(meta: &Path, ws: &str) -> Vec<Value> {
    Store::new(meta)
        .read(ws)
        .into_iter()
        .map(Value::Object)
        .collect()
}

fn fold(records: Vec<Object>) -> Vec<Item> {
    let mut folded = resolve(records, 0.0);

    folded
        .findings
        .sort_by(|left, right| at(&left.record).total_cmp(&at(&right.record)));
    folded.findings.iter().filter_map(item).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn every_run_is_listed_with_its_newest_outcome() {
        let meta = tempfile::tempdir().expect("a folder");
        let dir = meta.path().join("findings");
        std::fs::create_dir_all(&dir).expect("the store");
        std::fs::write(
            dir.join("w.jsonl"),
            concat!(
                r#"{"kind":"finding","id":"a","at":1,"ws":"w","sha":"aaa1111"}"#,
                "\n",
                r#"{"kind":"finding","id":"b","at":2,"ws":"w"}"#,
                "\n",
                r#"{"kind":"disposition","id":"a","at":3,"ws":"w","outcome":"actioned","fixSha":"bbb2222"}"#,
                "\n",
                r#"{"kind":"finding","id":"c","at":4,"ws":"w"}"#,
                "\n",
                r#"{"kind":"disposition","id":"b","at":5,"ws":"w","outcome":"not-actioned","reason":"wont-fix","note":"by design"}"#,
                "\n",
                r#"{"kind":"disposition","id":"c","at":6,"ws":"w","outcome":"not-actioned","reason":"needs-human"}"#,
                "\n",
            ),
        )
        .expect("the file");

        let got: Vec<_> = read(meta.path(), "w")
            .into_iter()
            .map(|item| (item.id, item.sha, item.outcome))
            .collect();

        assert_eq!(
            got,
            [
                (
                    "a".to_owned(),
                    Some("aaa1111".to_owned()),
                    Outcome::Fixed {
                        sha: Some("bbb2222".to_owned())
                    }
                ),
                (
                    "b".to_owned(),
                    None,
                    Outcome::Skipped {
                        reason: Some("by design".to_owned())
                    }
                ),
                (
                    "c".to_owned(),
                    None,
                    Outcome::Open {
                        reason: Some("needs-human".to_owned())
                    }
                ),
            ]
        );
    }
}
