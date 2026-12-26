//! Which review rows a refresh may keep: a PR whose probe line has not moved is not read again.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::gates::gate_row;

/// One PR as the probe listed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// Its node id.
    pub id: String,
    /// Its URL.
    pub url: String,
    /// Its line of the probe's signature: URL, update time and CI state.
    pub line: String,
}

/// The held rows that stand, and the ids of the PRs to read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reuse {
    /// Held rows, without the CI gate and linked PRs the refresh applies again.
    pub kept: Vec<Value>,
    /// The PRs to read, in the order listed.
    pub ids: Vec<String>,
}

/// Splits `listed` against the `rows` and `signature` of the last read; no signature reads every PR.
#[must_use]
pub fn split_reuse<'a>(
    listed: impl IntoIterator<Item = &'a Listed>,
    signature: Option<&str>,
    rows: &[Value],
) -> Reuse {
    let lines: HashSet<&str> = signature.map_or_else(HashSet::new, |held| held.lines().collect());
    let held: HashMap<&str, &Value> = rows
        .iter()
        .filter_map(|row| Some((row.get("url")?.as_str()?, row)))
        .collect();
    let mut seen = HashSet::new();

    listed
        .into_iter()
        .filter(|pull| seen.insert(pull.id.as_str()))
        .fold(Reuse::default(), |mut out, pull| {
            let row = held
                .get(pull.url.as_str())
                .filter(|row| lines.contains(pull.line.as_str()) && settled(row));

            match row {
                Some(row) => out.kept.push(bare(row)),
                None => out.ids.push(pull.id.clone()),
            }

            out
        })
}

/// An open request whose mergeability GitHub has worked out; it computes that late, with no new update time.
fn settled(row: &Value) -> bool {
    row.get("mergeable").and_then(Value::as_str) != Some("UNKNOWN")
        && row.get("reviewRequested") != Some(&Value::Bool(false))
}

fn bare(row: &Value) -> Value {
    let mut out = gate_row(row, None);

    if let Some(fields) = out.as_object_mut() {
        fields.shift_remove("linked");
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn listed(url: &str, line: &str) -> Listed {
        Listed {
            id: format!("id-{url}"),
            url: url.to_owned(),
            line: line.to_owned(),
        }
    }

    #[test]
    fn only_moved_new_or_unsettled_rows_are_read() {
        let rows = [
            json!({ "url": "same", "ci": "success", "gated": true, "linked": [1] }),
            json!({ "url": "moved" }),
            json!({ "url": "unknown", "mergeable": "UNKNOWN" }),
            json!({ "url": "dismissed", "reviewRequested": false }),
        ];
        let found = [
            listed("same", "same 1 SUCCESS"),
            listed("moved", "moved 2 "),
            listed("unknown", "unknown 1 "),
            listed("dismissed", "dismissed 1 "),
            listed("new", "new 1 "),
        ];
        let held = "same 1 SUCCESS\nmoved 1 \nunknown 1 \ndismissed 1 \nnew 1 ";

        let got = split_reuse(&found, Some(held), &rows);

        assert_eq!(got.kept, [json!({ "url": "same", "ci": "pending" })]);
        assert_eq!(
            got.ids,
            ["id-moved", "id-unknown", "id-dismissed", "id-new"]
        );
    }

    #[test]
    fn no_signature_reads_every_listed_pr_once() {
        let found = [listed("a", "a 1 "), listed("a", "a 1 ")];

        let got = split_reuse(&found, None, &[json!({ "url": "a" })]);

        assert_eq!(got.kept, Vec::<Value>::new());
        assert_eq!(got.ids, ["id-a"]);
    }
}
