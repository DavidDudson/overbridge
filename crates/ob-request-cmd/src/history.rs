//! A request's decisions in the workspace's history, so `overbridge history` and the perf views see how often agents ask. Program name only:
//! never the arguments or the agent's reason (`src/request-history.ts`).

use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::Path;

use serde_json::{Value, json};

/// A history file is cut to its newest half once it passes this size.
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The file name a workspace's history keeps: every UTF-16 unit outside `\w @ . -` becomes `_`.
fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|letter| {
            if letter.is_ascii_alphanumeric() || matches!(letter, '_' | '@' | '.' | '-') {
                letter.to_string()
            } else {
                "_".repeat(letter.len_utf16())
            }
        })
        .collect()
}

fn cut_to_newest_half(file: &Path) -> std::io::Result<()> {
    let text = fs::read_to_string(file)?;
    let lines: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

    fs::write(file, format!("{kept}\n"))
}

/// What one `request` history line says.
pub(crate) struct Event<'a> {
    pub(crate) what: &'a str,
    pub(crate) program: &'a str,
    pub(crate) tainted: bool,
    pub(crate) decision: Option<&'a str>,
    /// The exit code and milliseconds of a finished run.
    pub(crate) ran: Option<(Option<i64>, i64)>,
}

/// Append the event to `ws`'s history under `meta`. A failed write is dropped: history never stops a request.
pub(crate) fn record(meta: &Path, ws: &str, at: i64, event: &Event<'_>) {
    let dir = meta.join("history");
    let file = dir.join(format!("{}.jsonl", safe_name(ws)));
    let mut line = json!({
        "kind": "request",
        "at": at,
        "event": event.what,
        "program": event.program,
        "tainted": event.tainted,
    });

    if let (Some(decision), Some(map)) = (event.decision, line.as_object_mut()) {
        map.insert("decision".to_owned(), Value::String(decision.to_owned()));
    }
    if let (Some((exit, ms)), Some(map)) = (event.ran, line.as_object_mut()) {
        map.insert("exit".to_owned(), json!(exit));
        map.insert("ms".to_owned(), json!(ms));
    }
    if !dir.exists()
        && fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&dir)
            .is_err()
    {
        return;
    }
    if ob_fs::append(&file, &[line]).is_ok()
        && fs::metadata(&file).is_ok_and(|meta| meta.len() > MAX_FILE_BYTES)
    {
        drop(cut_to_newest_half(&file));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn a_workspace_name_is_made_file_safe_per_utf16_unit() {
        assert_eq!(safe_name("w1/é.x@y-z_0"), "w1__.x@y-z_0");
        assert_eq!(safe_name("a\u{1F600}b"), "a__b");
    }
}
