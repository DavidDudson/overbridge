//! The markers of a session's lifetime: the automatic-compaction marker (`markCompact` in `src/agent-hook.ts`), the running subagents
//! (`src/agent-state.ts`) and what a subagent cost (`recordHistory` for `SubagentStop`).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use ob_shellview::js::utf16_prefix;
use ob_turn::usage::{MAX_READ_BYTES, parse_usage};
use serde_json::{Map, Value};

use crate::tooling::marker_name;
use crate::util::{is_tool_name, plain_dir};

/// End reasons that start another session in the same pane.
const CONTINUING_END_REASONS: [&str; 2] = ["clear", "resume"];

/// Whether a session ending for `reason` is followed at once by another.
pub(crate) fn continuing_end(reason: Option<&str>) -> bool {
    reason.is_some_and(|r| CONTINUING_END_REASONS.contains(&r))
}

/// Note that `ws` just auto-compacted.
pub(crate) fn mark_compact(meta: &Path, ws: &str, now: u64) -> std::io::Result<()> {
    plain_dir(&meta.join("agent"))?;

    fs::write(
        meta.join("agent").join(format!("{ws}.compact")),
        now.to_string(),
    )
}

fn sub_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.sub"))
}

/// Note that subagent `id` started for `ws`; the marker holds its type, for the usage view's tree.
pub(crate) fn mark_subagent(meta: &Path, ws: &str, id: &str, kind: &str) -> std::io::Result<()> {
    let dir = sub_dir(meta, ws);

    plain_dir(&dir)?;

    fs::write(
        dir.join(marker_name(id)),
        if is_tool_name(kind) { kind } else { "" },
    )
}

/// Forget subagent `id`.
pub(crate) fn clear_subagent(meta: &Path, ws: &str, id: &str) {
    drop(fs::remove_file(sub_dir(meta, ws).join(marker_name(id))));
}

/// Forget every subagent of `ws`.
pub(crate) fn clear_subagents(meta: &Path, ws: &str) {
    drop(fs::remove_dir_all(sub_dir(meta, ws)));
}

/// The newest part of a transcript as whole lines.
fn read_tail(path: &str) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let from = size.saturating_sub(MAX_READ_BYTES);
    let mut buf = Vec::new();

    file.seek(SeekFrom::Start(from))?;
    file.take(MAX_READ_BYTES).read_to_end(&mut buf)?;

    let text = String::from_utf8_lossy(&buf).into_owned();

    Ok(if from > 0 {
        text.find('\n').map_or_else(String::new, |i| {
            text.get(i + 1..).unwrap_or_default().to_owned()
        })
    } else {
        text
    })
}

/// What a subagent cost, read from its own transcript when it stopped.
pub(crate) fn subagent_record(
    transcript: &str,
    id: &str,
    kind: Option<&str>,
    at: u64,
) -> Option<Value> {
    let usage = parse_usage(&read_tail(transcript).ok()?)?;
    let mut record = Map::new();

    record.insert("kind".into(), "subagent".into());
    record.insert("at".into(), at.into());
    record.insert("agent".into(), utf16_prefix(id, 80).into());
    record.insert("usage".into(), usage.to_json());

    if let Some(kind) = kind.filter(|k| !k.is_empty()) {
        record.insert("atype".into(), utf16_prefix(kind, 80).into());
    }

    Some(Value::Object(record))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_subagent_marker_holds_its_type_and_goes_when_it_stops() {
        let meta = tempfile::tempdir().unwrap();
        let marker = meta.path().join("agent/w.sub/a1");

        mark_subagent(meta.path(), "w", "a1", "Explore").unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "Explore");
        mark_subagent(meta.path(), "w", "a1", "not a tool name!").unwrap();
        assert_eq!(fs::read_to_string(&marker).unwrap(), "");
        clear_subagent(meta.path(), "w", "a1");
        assert_eq!(marker.exists(), false);
    }

    #[test]
    fn only_clear_and_resume_continue_a_session() {
        assert_eq!(
            ["clear", "resume", "logout", "other"].map(|r| continuing_end(Some(r))),
            [true, true, false, false]
        );
        assert_eq!(continuing_end(None), false);
    }

    #[test]
    fn the_compact_marker_holds_the_time() {
        let meta = tempfile::tempdir().unwrap();

        mark_compact(meta.path(), "w", 1234).unwrap();
        assert_eq!(
            fs::read_to_string(meta.path().join("agent/w.compact")).unwrap(),
            "1234"
        );
    }
}
