//! The durable store of findings: one JSON line per record in `<meta>/findings/<ws>.jsonl` (0600).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::DirBuilder;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::Value;

use crate::failure::Failure;
use crate::fields::Object;
use crate::record::Finding;

const KINDS: [&str; 4] = ["finding", "disposition", "finding-link", "finding-triage"];

/// Every UTF-16 unit outside `[\w@.-]` becomes `_`.
pub(crate) fn safe(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch.to_string()
            } else {
                "_".repeat(ch.len_utf16())
            }
        })
        .collect()
}

fn is_stored(record: &Value) -> bool {
    record.as_object().is_some_and(|map| {
        map.get("at").is_some_and(Value::is_number)
            && map
                .get("kind")
                .and_then(Value::as_str)
                .is_some_and(|kind| KINDS.contains(&kind))
    })
}

fn text<'rec>(record: &'rec Value, key: &str) -> Option<&'rec str> {
    record.get(key).and_then(Value::as_str)
}

#[derive(Debug)]
pub(crate) struct Store {
    dir: PathBuf,
}

impl Store {
    pub(crate) fn new(meta: &Path) -> Self {
        Self {
            dir: meta.join("findings"),
        }
    }

    /// The metadata folder the store sits in.
    pub(crate) fn meta(&self) -> &Path {
        self.dir.parent().unwrap_or(&self.dir)
    }

    fn file(&self, ws: &str) -> PathBuf {
        self.dir.join(format!("{}.jsonl", safe(ws)))
    }

    /// A missing or damaged file has none.
    fn records(&self, ws: &str) -> Vec<Value> {
        ob_fs::read::<Value>(&self.file(ws))
            .map_or_default(|lines| lines.filter(is_stored).collect())
    }

    pub(crate) fn read(&self, ws: &str) -> Vec<Object> {
        self.records(ws)
            .into_iter()
            .filter_map(|record| match record {
                Value::Object(object) => Some(object),
                Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_)
                | Value::Array(_) => None,
            })
            .collect()
    }

    /// Files in name order: the folder listing order is undefined.
    pub(crate) fn read_all(&self) -> Vec<Object> {
        self.workspaces()
            .iter()
            .flat_map(|stem| self.read(stem))
            .collect()
    }

    /// Every workspace with a file, in name order.
    pub(crate) fn workspaces(&self) -> Vec<String> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut stems: Vec<String> = entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter_map(|name| name.strip_suffix(".jsonl").map(str::to_owned))
            .collect();

        stems.sort();
        stems
    }

    /// What a disposition or link may name.
    pub(crate) fn known(&self, ws: &str) -> BTreeSet<String> {
        let mut names = BTreeSet::new();

        for record in self.records(ws) {
            if text(&record, "kind") != Some("finding") {
                continue;
            }
            names.extend(text(&record, "id").map(str::to_owned));
            names.extend(
                text(&record, "thread")
                    .filter(|thread| !thread.is_empty())
                    .map(str::to_owned),
            );
        }

        names
    }

    /// The ids and threads whose newest decision is the user's.
    pub(crate) fn user_decided(&self, ws: &str) -> BTreeSet<String> {
        let mut records = self.records(ws);
        records.sort_by_key(|record| record.get("at").and_then(Value::as_u64));
        let newest: BTreeMap<&str, bool> = records
            .iter()
            .filter(|record| text(record, "kind") == Some("disposition"))
            .filter_map(|record| Some((text(record, "id")?, text(record, "by") == Some("user"))))
            .collect();
        let threads = records
            .iter()
            .filter(|record| text(record, "kind") == Some("finding"))
            .filter_map(|record| {
                let pair = [text(record, "id")?, text(record, "thread")?];

                pair.iter()
                    .any(|name| newest.get(name) == Some(&true))
                    .then_some(pair)
            })
            .flatten();

        newest
            .iter()
            .filter_map(|(id, user)| user.then_some(*id))
            .chain(threads)
            .map(str::to_owned)
            .collect()
    }

    /// The repo, branch and PR of the finding `id` names, by its id or thread.
    pub(crate) fn placement(&self, ws: &str, id: &str) -> Option<[Option<Value>; 3]> {
        self.records(ws)
            .into_iter()
            .filter(|record| text(record, "kind") == Some("finding"))
            .find(|record| text(record, "id") == Some(id) || text(record, "thread") == Some(id))
            .map(|record| ["repo", "branch", "pr"].map(|key| record.get(key).cloned()))
    }

    /// One write; a new folder is made private (0700). Nothing to append makes no file.
    pub(crate) fn append<Record: Serialize>(
        &self,
        ws: &str,
        records: &[Record],
    ) -> Result<(), Failure> {
        if records.is_empty() {
            return Ok(());
        }
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.dir)
            .map_err(|err| Failure(format!("{}: {err}", self.dir.display())))?;

        ob_fs::append(&self.file(ws), records).map_err(|err| Failure(err.to_string()))
    }

    pub(crate) fn finding_ids(&self, ws: &str) -> BTreeSet<String> {
        self.records(ws)
            .iter()
            .filter(|record| text(record, "kind") == Some("finding"))
            .filter_map(|record| text(record, "id").map(str::to_owned))
            .collect()
    }

    /// Skips ids already stored, so recording one twice neither grows the file nor moves it past a decision.
    pub(crate) fn append_findings(&self, ws: &str, found: Vec<Finding>) -> Result<(), Failure> {
        let have = self.finding_ids(ws);
        let fresh: Vec<Finding> = found
            .into_iter()
            .filter(|finding| !have.contains(&finding.id))
            .collect();

        self.append(ws, &fresh)
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_name_becomes_a_file_name_unit_by_unit() {
        let table = [
            ("w", "w"),
            ("a b/c", "a_b_c"),
            ("w.x@y-z_1", "w.x@y-z_1"),
            ("w\u{e9}", "w_"),
            ("w\u{1f600}", "w__"),
        ];

        for (given, want) in table {
            assert_eq!(safe(given), want, "{given}");
            assert_eq!(
                safe(given).encode_utf16().count(),
                given.encode_utf16().count(),
                "{given}: length"
            );
        }
    }

    #[test]
    fn a_new_store_is_private_and_a_finding_is_stored_once() {
        let meta = tempfile::tempdir().unwrap();
        let store = Store::new(meta.path());

        store
            .append(
                "w",
                &[json!({"kind": "finding", "id": "a", "at": 1, "thread": "T"})],
            )
            .unwrap();
        store
            .append("w", &[json!("not a record"), json!({"kind": "x", "at": 1})])
            .unwrap();

        let dir = meta.path().join("findings");

        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            std::fs::metadata(dir.join("w.jsonl"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o600
        );
        assert_eq!(
            store.known("w").into_iter().collect::<Vec<_>>(),
            vec!["T".to_owned(), "a".to_owned()]
        );
        assert_eq!(store.records("w").len(), 1);
    }
}
