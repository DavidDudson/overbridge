//! Zero-comments mode's after-the-call nudge: `src/zero-comments-nudge.ts`. An `Edit`, `Write` or `MultiEdit` that adds comments or touches README/docs gets advice,
//! never a block. The mode is a marker file the scaffold writes. Each file is nudged once per turn (`<meta>/agent/<ws>.zero-comments.seen.json`, cleared by the next prompt).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::comments::added_comments;
use crate::edits::edit_record;
use crate::util::str_field;

fn marker(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.zero-comments"))
}

fn seen_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent")
        .join(format!("{ws}.zero-comments.seen.json"))
}

fn read_seen(meta: &Path, ws: &str) -> Vec<Value> {
    fs::read_to_string(seen_path(meta, ws))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| {
            raw.as_array().map(|arg| {
                arg.iter()
                    .filter(|value| value.is_string())
                    .cloned()
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// The advice for one finished edit call, or `None`: mode off, not an edit, nothing to say, or the file already nudged this turn.
pub(crate) fn zero_comments_advice(
    root: &Path,
    meta: &Path,
    ws: &str,
    input: &Value,
) -> Option<String> {
    if !marker(meta, ws).exists() {
        return None;
    }

    let record = edit_record(root, ws, input)?;
    let path = str_field(&record, "path")?;
    let added = added_comments(path, str_field(&record, "patch")?);

    if added.comments.is_empty() && !added.docs {
        return None;
    }

    let mut seen = read_seen(meta, ws);

    if seen.iter().any(|text| text.as_str() == Some(path)) {
        return None;
    }

    seen.push(Value::from(path));
    fs::write(seen_path(meta, ws), Value::Array(seen).to_string()).ok()?;

    let mut parts: Vec<String> = Vec::new();

    if let Some(first) = added.comments.first() {
        let count = added.comments.len();

        parts.push(format!(
            "{count} added comment line{} (from line {})",
            if count == 1 { "" } else { "s" },
            first.line
        ));
    }

    if added.docs {
        parts.push("a README or docs change".to_owned());
    }

    Some(format!(
        "Zero-comments mode: this edit to {path} has {}. Remove {} unless the code they describe is deleted; the end-of-work step offers comments worth keeping. Licence headers and generated files are exempt.",
        parts.join(" and "),
        if added.comments.is_empty() {
            "it"
        } else {
            "the comments"
        }
    ))
}
