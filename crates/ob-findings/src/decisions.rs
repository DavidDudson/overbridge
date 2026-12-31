//! The decisions a mob review records on a workspace's findings, read back.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// `safeName`: anything but a word character, `@`, `.` or `-` becomes `_`.
#[must_use]
pub fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|found| {
            if found.is_ascii_alphanumeric() || matches!(found, '_' | '@' | '.' | '-') {
                found
            } else {
                '_'
            }
        })
        .collect()
}

/// Each finding's newest decision in `file` taken in `span`: true when it was actioned.
#[must_use]
pub fn newest_decisions(file: &Path, span: Range<f64>) -> BTreeMap<String, bool> {
    ob_fs::read::<Value>(file).map_or_default(|lines| {
        lines
            .filter(|line| line.get("kind").and_then(Value::as_str) == Some("disposition"))
            .filter(|line| span.contains(&line.get("at").and_then(Value::as_f64).unwrap_or(0.0)))
            .filter_map(|line| {
                let actioned = line.get("outcome").and_then(Value::as_str) == Some("actioned");

                Some((line.get("id")?.as_str()?.to_owned(), actioned))
            })
            .collect()
    })
}

/// The file the decisions on `ws`'s findings are kept in.
#[must_use]
pub fn decisions_file(meta: &Path, ws: &str) -> PathBuf {
    meta.join("findings")
        .join(format!("{}.jsonl", safe_name(ws)))
}

/// The decisions on `ws`'s findings made in `span`, by finding id: true when fixed. The span ends where
/// the next panel starts, whose findings can carry the same ids.
#[must_use]
pub fn decided(meta: &Path, ws: &str, span: Range<f64>) -> BTreeMap<String, bool> {
    newest_decisions(&decisions_file(meta, ws), span)
}
