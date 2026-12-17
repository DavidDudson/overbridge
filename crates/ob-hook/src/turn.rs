//! `<meta>/agent/<ws>.turn.json`: the last turn's receipt (`recordTurn`). Only the events this crate handles change it.

use std::fs;
use std::path::Path;

use ob_fs::write_atomic;
use serde_json::{Map, Value};

use crate::util::plain_dir;

/// Tools whose successful call counts as an edit.
const EDIT_TOOLS: &[&str] = &["Edit", "Write", "MultiEdit", "NotebookEdit"];

const KEYS: [&str; 5] = ["startedAt", "endedAt", "edits", "errors", "compactedAt"];

/// What `event` does to the receipt: a key to add one to, `None` to reset the file, or nothing.
enum Change {
    Bump(&'static str),
    /// Set a key to the time of the event.
    Stamp(&'static str),
    /// A prompt starts a new receipt: only the last compaction survives.
    Prompt,
    Reset,
}

fn change(event: &str, tool: Option<&str>, source: Option<&str>) -> Option<Change> {
    match event {
        "SessionStart" => (!matches!(source, Some("resume" | "compact"))).then_some(Change::Reset),
        "PostToolUse" => tool
            .filter(|tool| EDIT_TOOLS.contains(tool))
            .map(|_| Change::Bump("edits")),
        "PostToolUseFailure" => Some(Change::Bump("errors")),
        "UserPromptSubmit" => Some(Change::Prompt),
        "Stop" => Some(Change::Stamp("endedAt")),
        "PreCompact" => Some(Change::Stamp("compactedAt")),
        _ => None,
    }
}

/// The numeric fields of the old file, in the order `turnFrom` reads them.
fn read(file: &Path) -> Vec<(&'static str, u64)> {
    let raw: Option<Value> = fs::read(file)
        .ok()
        .and_then(|block| serde_json::from_slice(&block).ok());

    KEYS.iter()
        .filter_map(|key| raw.as_ref()?.get(*key)?.as_u64().map(|count| (*key, count)))
        .collect()
}

/// A hook event as the receipt sees it: its name, the tool it ran and where a session started from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Event<'a> {
    pub name: &'a str,
    pub tool: Option<&'a str>,
    pub source: Option<&'a str>,
}

/// Apply `event` to `ws`'s receipt.
pub(crate) fn record(meta: &Path, ws: &str, event: &Event<'_>, now: u64) -> std::io::Result<()> {
    let Some(change) = change(event.name, event.tool, event.source) else {
        return Ok(());
    };
    let file = meta.join("agent").join(format!("{ws}.turn.json"));

    let mut fields = read(&file);

    match change {
        Change::Reset => {
            drop(fs::remove_file(&file));

            return Ok(());
        }
        Change::Bump(key) => match fields.iter_mut().find(|(field, _)| *field == key) {
            Some((_, name)) => *name = name.saturating_add(1),
            None => fields.push((key, 1)),
        },
        Change::Stamp(key) => match fields.iter_mut().find(|(field, _)| *field == key) {
            Some((_, name)) => *name = now,
            None => fields.push((key, now)),
        },
        Change::Prompt => {
            let compacted = fields
                .iter()
                .find(|(key, _)| *key == "compactedAt")
                .copied();

            fields = compacted.into_iter().collect();
            fields.extend([("startedAt", now), ("edits", 0), ("errors", 0)]);
        }
    }

    if let Some(dir) = file.parent() {
        plain_dir(dir)?;
    }

    let object: Map<String, Value> = fields
        .into_iter()
        .map(|(key, count)| (key.to_owned(), count.into()))
        .collect();

    write_atomic(&file, Value::Object(object).to_string().as_bytes()).map_err(std::io::Error::other)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn named<'a>(name: &'a str, source: Option<&'a str>) -> Event<'a> {
        Event {
            name,
            tool: None,
            source,
        }
    }

    fn run(meta: &Path, event: &str, tool: Option<&str>) -> String {
        let event = Event {
            name: event,
            tool,
            source: None,
        };

        record(meta, "w", &event, 5).unwrap();
        fs::read_to_string(meta.join("agent/w.turn.json")).unwrap_or_default()
    }

    #[test]
    fn edits_and_errors_count_in_the_order_the_typescript_hook_writes_them() {
        let meta = tempfile::tempdir().unwrap();

        assert_eq!(
            run(meta.path(), "PostToolUseFailure", Some("Bash")),
            r#"{"errors":1}"#
        );
        assert_eq!(
            run(meta.path(), "PostToolUse", Some("Edit")),
            r#"{"errors":1,"edits":1}"#,
            "a new key goes last"
        );
        assert_eq!(
            run(meta.path(), "PostToolUse", Some("Write")),
            r#"{"edits":2,"errors":1}"#,
            "a reread file lists known keys in table order"
        );
        assert_eq!(
            run(meta.path(), "PostToolUse", Some("Read")),
            r#"{"edits":2,"errors":1}"#,
            "a Read is not an edit"
        );
    }

    #[test]
    fn a_prompt_restarts_the_receipt_and_a_stop_stamps_its_end() {
        let meta = tempfile::tempdir().unwrap();

        run(meta.path(), "PostToolUseFailure", None);
        fs::write(
            meta.path().join("agent/w.turn.json"),
            r#"{"errors":3,"compactedAt":2}"#,
        )
        .unwrap();
        record(meta.path(), "w", &named("UserPromptSubmit", None), 10).unwrap();
        assert_eq!(
            fs::read_to_string(meta.path().join("agent/w.turn.json")).unwrap(),
            r#"{"compactedAt":2,"startedAt":10,"edits":0,"errors":0}"#
        );
        record(meta.path(), "w", &named("Stop", None), 20).unwrap();
        assert_eq!(
            fs::read_to_string(meta.path().join("agent/w.turn.json")).unwrap(),
            r#"{"startedAt":10,"edits":0,"errors":0,"compactedAt":2,"endedAt":20}"#
        );
    }

    #[test]
    fn a_fresh_session_forgets_the_last_turn_but_a_resume_keeps_it() {
        let meta = tempfile::tempdir().unwrap();

        run(meta.path(), "PostToolUseFailure", None);
        record(meta.path(), "w", &named("SessionStart", Some("resume")), 5).unwrap();
        assert!(
            meta.path().join("agent/w.turn.json").exists(),
            "kept on resume"
        );
        record(meta.path(), "w", &named("SessionStart", Some("startup")), 5).unwrap();
        assert!(
            !meta.path().join("agent/w.turn.json").exists(),
            "reset on startup"
        );
    }
}
