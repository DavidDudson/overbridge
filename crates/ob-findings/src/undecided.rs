//! The findings of a branch that nobody has decided on yet, which hold back shipping it.

use std::path::Path;

use serde_json::{Map, Value};

use crate::resolve::resolve;
use crate::store::Store;

/// A finding with no decision, or one left as `needs-human`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undecided {
    pub id: String,
    pub file: String,
    pub line: u64,
}

fn text<'rec>(record: &'rec Map<String, Value>, key: &str) -> Option<&'rec str> {
    record.get(key).and_then(Value::as_str)
}

/// The undecided findings of `branch` in the workspace `ws`, for a repo known by any of `repos`. A review thread's
/// finding names a PR and no branch, so it counts only for that `pr`.
#[must_use]
pub fn undecided(
    meta: &Path,
    ws: &str,
    repos: &[&str],
    branch: &str,
    pr: Option<u64>,
) -> Vec<Undecided> {
    let shipped = |record: &Map<String, Value>| {
        let ours = text(record, "repo").is_none_or(|found| repos.contains(&found));
        let here = text(record, "branch").map_or_else(
            || {
                record
                    .get("pr")
                    .and_then(Value::as_u64)
                    .is_none_or(|of| pr == Some(of))
            },
            |found| found == branch,
        );

        ours && here
    };

    resolve(Store::new(meta).read(ws), 0.0)
        .findings
        .into_iter()
        .filter(|found| shipped(&found.record))
        .filter(|found| {
            found
                .disposition
                .as_ref()
                .is_none_or(|decision| text(decision, "reason") == Some("needs-human"))
        })
        .map(|found| Undecided {
            id: text(&found.record, "id").unwrap_or_default().to_owned(),
            file: text(&found.record, "file").unwrap_or_default().to_owned(),
            line: found
                .record
                .get("line")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_branch_is_held_by_what_nobody_decided() {
        let root = tempfile::tempdir().expect("root");
        let finding = |id: &str, branch: Option<&str>| {
            let mut line = json!({"kind": "finding", "id": id, "at": 1, "ws": "w",
                "repo": "app", "file": "a.rs", "line": 3});

            if let (Some(branch), Some(fields)) = (branch, line.as_object_mut()) {
                fields.insert("branch".to_owned(), json!(branch));
            }

            line
        };
        let decided = |id: &str, outcome: &str, reason: &str| json!({"kind": "disposition", "id": id, "at": 2, "ws": "w", "outcome": outcome, "reason": reason});

        let stored = Store::new(root.path()).append(
            "w",
            &[
                finding("open", Some("feat")),
                finding("thread", None),
                finding("human", Some("feat")),
                finding("fixed", Some("feat")),
                finding("dismissed", Some("feat")),
                finding("elsewhere", Some("other")),
                json!({"kind": "finding", "id": "own-pr", "at": 1, "ws": "w", "repo": "app-service", "pr": 7}),
                json!({"kind": "finding", "id": "other-pr", "at": 1, "ws": "w", "repo": "app", "pr": 8}),
                decided("human", "not-actioned", "needs-human"),
                decided("fixed", "actioned", ""),
                decided("dismissed", "not-actioned", "outdated"),
            ],
        );

        stored.map_err(|failure| failure.0).expect("stored");

        let held: Vec<String> =
            undecided(root.path(), "w", &["app", "app-service"], "feat", Some(7))
                .into_iter()
                .map(|found| found.id)
                .collect();

        assert_eq!(held, ["open", "thread", "human", "own-pr"]);
    }
}
