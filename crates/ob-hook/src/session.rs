//! Session lifetime markers: automatic compaction, running subagents and what a subagent cost.

use std::fs;
use std::path::{Path, PathBuf};

use ob_shellview::js::utf16_prefix;
use ob_turn::usage::{self, MAX_READ_BYTES};
use serde_json::{Map, Value};

use crate::stop::read_tail;
use crate::tooling::marker_name;
use crate::turn;
use crate::util::{is_tool_name, plain_dir};

/// End reasons that start another session in the same pane.
const CONTINUING_END_REASONS: [&str; 2] = ["clear", "resume"];

/// Whether a session ending for `reason` is followed at once by another.
pub(crate) fn continuing_end(reason: Option<&str>) -> bool {
    reason.is_some_and(|reason| CONTINUING_END_REASONS.contains(&reason))
}

/// Keep or settle what the main agent's turn owes, before `event` erases the evidence of it.
pub(crate) fn owed_turn(meta: &Path, ws: &str, event: &str, input: &Value) {
    let field = |key| input.get(key).and_then(Value::as_str);
    if field("agent_id").is_some() {
        return;
    }
    let done = match (event, field("source"), field("reason")) {
        ("SessionStart", Some("startup" | "resume"), _) => ob_fs::owed::keep(meta, ws),
        ("SessionEnd", _, Some("prompt_input_exit" | "logout")) | ("Interrupt", ..) => {
            ob_fs::owed::settle(meta, ws)
        }
        ("SessionEnd", _, reason) if !continuing_end(reason) => ob_fs::owed::keep(meta, ws),
        ("UserPromptSubmit", ..) => {
            ob_fs::owed::prompted(meta, ws);
            Ok(())
        }
        _ => Ok(()),
    };

    drop(done);
}

/// A turn the inbox woke starts without a prompt: record it as one.
pub fn woken(meta: &Path, ws: &str, now: u64) {
    ob_fs::owed::prompted(meta, ws);
    let prompt = turn::Event {
        name: "UserPromptSubmit",
        tool: None,
        source: None,
    };
    drop(turn::record(meta, ws, &prompt, now));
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

/// Mark subagent `id` as started for `ws`; the marker holds its type, for the usage view's tree.
pub(crate) fn mark_subagent(meta: &Path, ws: &str, id: &str, kind: &str) -> std::io::Result<()> {
    let dir = sub_dir(meta, ws);

    plain_dir(&dir)?;

    fs::write(
        dir.join(marker_name(id)),
        if is_tool_name(kind) { kind } else { "" },
    )
}

fn paused_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.paused"))
}

pub(crate) fn is_background(meta: &Path, ws: &str, id: &str) -> bool {
    !id.is_empty() && background_dir(meta, ws).join(marker_name(id)).exists()
}

pub(crate) fn pause_subagents(meta: &Path, ws: &str) {
    let paused = paused_dir(meta, ws);
    let Ok(entries) = fs::read_dir(sub_dir(meta, ws)) else {
        return;
    };

    if plain_dir(&paused).is_err() {
        return;
    }

    for entry in entries.flatten() {
        if is_background(meta, ws, &entry.file_name().to_string_lossy()) {
            continue;
        }

        drop(ob_fs::move_path(
            &entry.path(),
            &paused.join(entry.file_name()),
        ));
    }
}

pub(crate) fn resume_subagent(meta: &Path, ws: &str, id: &str) {
    let name = marker_name(id);

    drop(ob_fs::move_path(
        &paused_dir(meta, ws).join(&name),
        &sub_dir(meta, ws).join(&name),
    ));
}

/// Forget subagent `id`.
pub(crate) fn clear_subagent(meta: &Path, ws: &str, id: &str) {
    for dir in [sub_dir(meta, ws), paused_dir(meta, ws)] {
        drop(fs::remove_file(dir.join(marker_name(id))));
    }
}

/// Forget every subagent of `ws`.
pub(crate) fn clear_subagents(meta: &Path, ws: &str) {
    drop(fs::remove_dir_all(sub_dir(meta, ws)));
    drop(fs::remove_dir_all(paused_dir(meta, ws)));
}

fn background_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.bg"))
}

pub(crate) fn mark_background(
    meta: &Path,
    ws: &str,
    id: &str,
    description: &str,
) -> std::io::Result<()> {
    let dir = background_dir(meta, ws);

    plain_dir(&dir)?;

    fs::write(dir.join(marker_name(id)), description)
}

pub(crate) fn take_background(meta: &Path, ws: &str, id: &str) -> Option<String> {
    let marker = background_dir(meta, ws).join(marker_name(id));
    let description = fs::read_to_string(&marker).ok()?;

    fs::remove_file(marker).ok()?;

    Some(description)
}

pub(crate) fn clear_backgrounds(meta: &Path, ws: &str) {
    drop(fs::remove_dir_all(background_dir(meta, ws)));
}

/// A stopped subagent's cost, read from its own transcript.
pub(crate) fn subagent_record(
    transcript: &str,
    id: &str,
    kind: Option<&str>,
    at: u64,
) -> Option<Value> {
    let usage = usage::parse(&read_tail(Path::new(transcript), MAX_READ_BYTES).ok()?)?;
    let mut record = Map::new();

    record.insert("kind".into(), "subagent".into());
    record.insert("at".into(), at.into());
    record.insert("agent".into(), utf16_prefix(id, 80).into());
    record.insert("usage".into(), usage.to_json());

    if let Some(kind) = kind.filter(|key| !key.is_empty()) {
        record.insert("atype".into(), utf16_prefix(kind, 80).into());
    }

    Some(Value::Object(record))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn a_woken_turn_is_owed_though_the_last_one_was_settled() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path();
        ob_fs::owed::settle(meta, "w").unwrap();
        ob_fs::owed::set_owner(meta, "w", 1, "boot").unwrap();

        woken(meta, "w", 7);

        let owed = ob_fs::owed::abandoned(meta, "w", "boot", &|_| false);
        assert!(owed.is_some());
    }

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

    #[rstest::rstest]
    #[case::crash_restart("SessionStart", json!({"source": "resume"}), true)]
    #[case::killed_from_outside("SessionEnd", json!({"reason": "other"}), true)]
    #[case::exit_by_the_user("SessionEnd", json!({"reason": "prompt_input_exit"}), false)]
    #[case::interrupted_by_the_user("Interrupt", json!({}), false)]
    fn a_session_boundary_keeps_what_the_turn_owes_unless_a_person_ended_it(
        #[case] event: &str,
        #[case] input: Value,
        #[case] owed: bool,
    ) {
        let meta = tempfile::tempdir().unwrap();
        let calls = meta.path().join("agent/w.calls");
        fs::create_dir_all(&calls).unwrap();
        fs::write(calls.join("t1"), r#"{"agent":"","tool":"Edit"}"#).unwrap();

        owed_turn(meta.path(), "w", event, &input);
        fs::remove_dir_all(&calls).unwrap();

        let left = ob_fs::owed::abandoned(meta.path(), "w", "", &|_| true);
        assert_eq!(left.is_some(), owed);
    }

    #[test]
    fn only_clear_and_resume_continue_a_session() {
        assert_eq!(
            ["clear", "resume", "logout", "other"].map(|reason| continuing_end(Some(reason))),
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

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_stopped_subagents_cost_is_read_back() {
        let meta = tempfile::tempdir().unwrap();
        let transcript = meta.path().join("a.jsonl");
        fs::write(
            &transcript,
            concat!(
                r#"{"type":"assistant","message":{"id":"m1","model":"claude-x","usage":{"input_tokens":3,"output_tokens":5,"cache_read_input_tokens":7,"cache_creation_input_tokens":11}}}"#,
                "\n"
            ),
        )
        .unwrap();

        let line = subagent_record(transcript.to_str().unwrap(), "a1", Some("Explore"), 9)
            .unwrap()
            .to_string();
        let Ok(ob_history::record::Record::Subagent(row)) = serde_json::from_str(&line) else {
            panic!("not read as a subagent record");
        };
        let tokens = row.usage.tokens;

        assert_eq!(
            (row.at, row.agent.as_str(), row.atype.as_deref()),
            (9.0, "a1", Some("Explore"))
        );
        assert_eq!(
            [
                tokens.input,
                tokens.output,
                tokens.cache_read,
                tokens.cache_create,
                tokens.calls
            ],
            [3.0, 5.0, 7.0, 11.0, 1.0]
        );
        assert_eq!(row.usage.models.get("claude-x"), Some(&1.0));
    }
}
