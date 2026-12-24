//! The after-the-call nudge for `agent.approvals`: an `Edit`, `Write` or `MultiEdit` that makes a change the user has to approve gets
//! advice, never a block. The scaffold's marker lists the kinds. Each file is nudged once per turn (`<meta>/agent/<ws>.approvals.seen.json`, cleared by the next prompt).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::edits::edit_record;
use crate::util::str_field;
use ob_comments::{added_comments, is_generated_path, prose_kind};
use ob_config::Approvals;

fn seen_path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.approvals.seen.json"))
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

/// The advice for one finished edit call, or `None`: nothing needs approval, not an edit, nothing to say, or the file already nudged this turn.
pub(crate) fn approvals_advice(
    root: &Path,
    meta: &Path,
    ws: &str,
    input: &Value,
) -> Option<String> {
    let needed = Approvals::read_marker(meta, ws)?;
    let record = edit_record(root, ws, input)?;
    let path = str_field(&record, "path")?;
    let advice = advise(needed, path, str_field(&record, "patch")?)?;
    let mut seen = read_seen(meta, ws);

    if seen.iter().any(|text| text.as_str() == Some(path)) {
        return None;
    }

    seen.push(Value::from(path));
    fs::write(seen_path(meta, ws), Value::Array(seen).to_string()).ok()?;

    Some(advice)
}

fn advise(needed: Approvals, path: &str, diff: &str) -> Option<String> {
    if let Some(kind) = prose_kind(path) {
        if is_generated_path(path) || !needed.needs(kind) {
            return None;
        }

        return Some(format!(
            "Approvals: this edit to {path} is a {kind} change, which needs the user's approval (agent.approvals). Submit it with `propose_add` and `applied: true`, and commit it only once approved."
        ));
    }

    if !needed.needs("comments") {
        return None;
    }

    let added = added_comments(path, diff);
    let first = added.comments.first()?;
    let count = added.comments.len();

    Some(format!(
        "Approvals: this edit to {path} has {count} added comment line{} (from line {}), and comments need the user's approval. Remove the comments unless the code they describe is deleted; the end-of-work step offers the ones worth keeping. Licence headers and generated files are exempt.",
        if count == 1 { "" } else { "s" },
        first.line
    ))
}
