//! `<meta>/history/<ws>.jsonl`: the Claude record of each hook event.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use ob_fs::append;
use ob_shellview::js;
use ob_shellview::{bash_pattern, failure_class, output_size, script_profile};
use regress::Regex;
use serde_json::{Map, Value};

use crate::classify::{bash_class, bash_label};
use crate::missing_path::{PathScope, RealFs, missing_read};
use crate::prompt::is_watch_prompt;
use crate::util::{cut, private_dir, str_field, test};

/// A history file is cut to its newest half once it passes this size.
pub(crate) const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// The recorded events this crate handles.
const RECORDED: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "SessionEnd",
    "PreCompact",
    "PostCompact",
    "StopFailure",
    "SubagentStart",
    "SubagentStop",
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
];

static NOT_FOUND: LazyLock<Regex> =
    LazyLock::new(|| js::re("not found|does not exist|no such file|ENOENT", "i"));

/// `ws` as a file name: anything outside `[A-Za-z0-9_@.-]` becomes `_`.
pub(crate) fn safe_name(ws: &str) -> String {
    ws.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '@' | '.' | '-') {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// `<meta>/<folder>/<ws>.jsonl`.
pub(crate) fn store_file(meta: &Path, folder: &str, ws: &str) -> PathBuf {
    meta.join(folder).join(format!("{}.jsonl", safe_name(ws)))
}

/// Whether a failure text says a file is missing.
pub(crate) fn is_not_found_error(error: Option<&str>) -> bool {
    test(&NOT_FOUND, error.unwrap_or(""))
}

/// Append `record` to `path`, cutting the file to its newest half past `max` bytes.
pub(crate) fn append_trim(path: &Path, record: &Value, max: u64) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        private_dir(dir)?;
    }

    append(path, std::slice::from_ref(record)).map_err(std::io::Error::other)?;

    if fs::metadata(path).is_ok_and(|modified_meta| modified_meta.len() > max) {
        let text = fs::read_to_string(path)?;
        let lines: Vec<&str> = text.split('\n').filter(|line| !line.is_empty()).collect();
        let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");

        ob_fs::write_atomic_mode(path, format!("{kept}\n").as_bytes(), 0o600)
            .map_err(std::io::Error::other)?;
    }

    Ok(())
}

fn tool_of(event: &str, input: &Value) -> Option<String> {
    matches!(event, "PreToolUse" | "PostToolUse" | "PostToolUseFailure")
        .then(|| {
            str_field(input, "tool_name")
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        })
        .flatten()
}

/// The non-empty string field `key` of the payload.
fn non_empty<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    str_field(input, key).filter(|text| !text.is_empty())
}

/// Records the payload's non-empty `field` as `key`.
fn put_text(record: &mut Map<String, Value>, input: &Value, field: &str, key: &str) {
    if let Some(text) = non_empty(input, field) {
        record.insert(key.into(), text.into());
    }
}

/// Records the payload's non-empty `field` as `key`, cut to `limit`.
fn put_cut(record: &mut Map<String, Value>, input: &Value, field: &str, key: &str, limit: usize) {
    if let Some(text) = non_empty(input, field) {
        record.insert(key.into(), cut(text, limit).into());
    }
}

/// The fields only some events carry: session, prompt size, notification type, source, compaction trigger, subagent.
fn add_event_fields(record: &mut Map<String, Value>, event: &str, input: &Value) {
    match event {
        "SessionStart" => {
            put_text(record, input, "session_id", "session");
            put_cut(record, input, "source", "source", 20);
        }
        "UserPromptSubmit" => {
            put_text(record, input, "session_id", "session");

            if let Some(prompt) = non_empty(input, "prompt") {
                record.insert("chars".into(), js::utf16_len(prompt).into());

                if is_watch_prompt(Some(prompt)) {
                    record.insert("auto".into(), true.into());
                }
            }
        }
        "Stop" => put_text(record, input, "session_id", "session"),
        "Notification" => put_text(record, input, "notification_type", "ntype"),
        "PreCompact" | "PostCompact" => put_cut(record, input, "trigger", "trigger", 20),
        "SubagentStart" | "SubagentStop" if non_empty(input, "agent_id").is_some() => {
            put_cut(record, input, "agent_id", "agent", 80);
            put_cut(record, input, "agent_type", "atype", 80);
        }
        _ => {}
    }
}

/// The tool, its call id, the Bash class and the label of a tool event.
fn add_call_fields(
    record: &mut Map<String, Value>,
    input: &Value,
    tool: Option<&str>,
    command: Option<&str>,
    label: Option<String>,
) {
    if let Some(tool) = tool {
        record.insert("tool".into(), tool.into());
        put_text(record, input, "tool_use_id", "id");
    }

    if let Some(command) = command {
        record.insert("cls".into(), bash_class(command).into());
    }

    if let Some(label) = label {
        record.insert("label".into(), label.into());
    }
}

/// The record for a hook payload, or `None` for an event that is not recorded.
pub(crate) fn claude_record(input: &Value, at: u64) -> Option<Map<String, Value>> {
    let event = str_field(input, "hook_event_name").filter(|name| RECORDED.contains(name))?;
    let tool = tool_of(event, input);
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let command = tool
        .as_deref()
        .filter(|tool| *tool == "Bash")
        .and_then(|_| str_field(tool_input, "command"));
    let skill = tool
        .as_deref()
        .filter(|tool| *tool == "Skill")
        .and_then(|_| str_field(tool_input, "skill"))
        .map(|text| cut(text, 80));
    let label = command.map_or(skill, |command| {
        Some(bash_label(command)).filter(|line| !line.is_empty())
    });
    let mut record = Map::new();

    record.insert("kind".into(), "claude".into());
    record.insert("at".into(), at.into());
    record.insert("event".into(), event.into());
    add_call_fields(&mut record, input, tool.as_deref(), command, label);
    add_event_fields(&mut record, event, input);

    Some(record)
}

/// What a Bash call's start says: its pattern, segment and pipe counts, and script profile.
fn enrich_start(record: &mut Map<String, Value>, command: &str) {
    let pattern = bash_pattern(command);

    if !pattern.pattern.is_empty() {
        record.insert("pattern".into(), pattern.pattern.into());
    }

    if pattern.segs > 1 {
        record.insert("segs".into(), pattern.segs.into());
    }

    if pattern.pipes > 0 {
        record.insert("pipes".into(), pattern.pipes.into());
    }

    if let Some(script) =
        script_profile(command).and_then(|profile| serde_json::to_value(profile).ok())
    {
        record.insert("script".into(), script);
    }
}

/// What a finished call's response says: its size.
fn enrich_finished(record: &mut Map<String, Value>, input: &Value) {
    let Some(size) = output_size(input.get("tool_response")) else {
        return;
    };

    record.insert("out".into(), size.out.into());

    if size.err > 0 {
        record.insert("err".into(), size.err.into());
    }

    if size.lines > 0 {
        record.insert("lines".into(), size.lines.into());
    }
}

/// What a failed call says: the error size and its class.
fn enrich_failure(record: &mut Map<String, Value>, input: &Value, scope: &dyn Fn() -> PathScope) {
    let error = str_field(input, "error");

    if let Some(size) = output_size(error.map(|error| Value::String(error.to_owned())).as_ref())
        .filter(|size| size.out > 0)
    {
        record.insert("out".into(), size.out.into());
    }

    let interrupted = input.get("is_interrupt").and_then(Value::as_bool) == Some(true);

    let mut fail = failure_class(error.unwrap_or(""), interrupted);
    let path = str_field(input.get("tool_input").unwrap_or(&Value::Null), "file_path");

    // a Read of a missing file: say why, as a fixed class, so `history --by failures` shows which cause dominates
    if record.get("tool").and_then(Value::as_str) == Some("Read")
        && is_not_found_error(error)
        && let Some(missing) = missing_read(Some("Read"), path, scope, &RealFs)
    {
        fail.push_str(" (");
        fail.push_str(missing.cause.as_str());
        fail.push(')');
    }

    record.insert("fail".into(), fail.into());
}

/// Add what the payload says about the call: pattern and script on the start, size and failure class on the end.
pub(crate) fn enrich(
    record: &mut Map<String, Value>,
    input: &Value,
    scope: &dyn Fn() -> PathScope,
) {
    let event = record
        .get("event")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let is_bash = record.get("tool").and_then(Value::as_str) == Some("Bash");
    let command = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command");

    match (event.as_str(), command) {
        ("PreToolUse", Some(command)) if is_bash => enrich_start(record, command),
        ("PostToolUse", _) => enrich_finished(record, input),
        ("PostToolUseFailure", _) => enrich_failure(record, input, scope),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use ob_history::record::Record;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn line(input: &Value) -> String {
        let mut record = claude_record(input, 7).unwrap();

        enrich(&mut record, input, &nowhere);
        Value::Object(record).to_string()
    }

    fn nowhere() -> PathScope {
        PathScope {
            cwd: "/nowhere".into(),
            roots: vec!["/nowhere".into()],
            repos: Vec::new(),
        }
    }

    #[test]
    fn a_bash_start_records_its_pattern_and_never_its_text() {
        let input = json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1", "tool_input": {"command": "ls"}});

        assert_eq!(
            line(&input),
            r#"{"kind":"claude","at":7,"event":"PreToolUse","tool":"Bash","id":"t1","cls":"other","label":"ls","pattern":"ls"}"#
        );
    }

    #[test]
    fn a_finished_call_records_how_much_it_printed() {
        let input = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_use_id": "t1", "tool_input": {"command": "ls"}, "tool_response": {"stdout": "a\nb\n"}});

        assert_eq!(
            line(&input),
            r#"{"kind":"claude","at":7,"event":"PostToolUse","tool":"Bash","id":"t1","cls":"other","label":"ls","out":4,"lines":2}"#
        );
    }

    #[test]
    fn a_failure_records_its_class_not_its_message() {
        let input = json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash", "tool_input": {"command": "false"}, "error": "exit 1"});

        assert_eq!(
            line(&input),
            r#"{"kind":"claude","at":7,"event":"PostToolUseFailure","tool":"Bash","cls":"other","label":"false","out":6,"fail":"error: other"}"#
        );
    }

    #[test]
    fn session_and_notification_records_carry_their_own_fields() {
        let start =
            json!({"hook_event_name": "SessionStart", "source": "startup", "session_id": "s1"});
        let note =
            json!({"hook_event_name": "Notification", "notification_type": "permission_prompt"});

        assert_eq!(
            line(&start),
            r#"{"kind":"claude","at":7,"event":"SessionStart","session":"s1","source":"startup"}"#
        );
        assert_eq!(
            line(&note),
            r#"{"kind":"claude","at":7,"event":"Notification","ntype":"permission_prompt"}"#
        );
        assert_eq!(
            claude_record(&json!({"hook_event_name": "PermissionRequest"}), 7),
            None,
            "not a recorded event"
        );
    }

    #[test]
    fn a_file_past_its_limit_keeps_its_newest_half() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("h/w.jsonl");

        for step in 0..6 {
            append_trim(&path, &json!({"n": step}), 40).unwrap();
        }

        let text = fs::read_to_string(&path).unwrap();

        assert!(
            text.ends_with("{\"n\":5}\n"),
            "the newest line is kept: {text}"
        );
        assert!(!text.contains("{\"n\":0}"), "the oldest is cut: {text}");

        let before = dir.path().join("before");
        fs::hard_link(&path, &before).unwrap();
        append_trim(&path, &json!({"n": 6}), 1).unwrap();

        assert_eq!(
            fs::read_to_string(&before).unwrap(),
            format!("{text}{{\"n\":6}}\n"),
            "a reader of the old file never sees it cut"
        );
    }

    fn read(input: &Value) -> ob_history::record::Claude {
        let Ok(Record::Claude(row)) = serde_json::from_str(&line(input)) else {
            panic!("not read as a claude record");
        };
        row
    }

    #[test]
    #[expect(
        clippy::float_cmp,
        reason = "the reader holds whole numbers as exact floats"
    )]
    fn a_tool_start_is_read_back() {
        let command = r#"python3 -c 'import json; json.load(open("in")); open("out", "w").write("x")' | wc -l; pwd"#;
        let row = read(
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_use_id": "t1", "tool_input": {"command": command}}),
        );
        let script = row.script.as_deref().expect("a script");

        assert_eq!(
            (
                row.at,
                row.event.as_str(),
                row.tool.as_deref(),
                row.id.as_deref()
            ),
            (7.0, "PreToolUse", Some("Bash"), Some("t1"))
        );
        assert_eq!(
            (
                row.cls.as_deref(),
                row.label.as_deref(),
                row.pattern.as_deref()
            ),
            (
                Some("other"),
                Some("python3"),
                Some("python3 -c S | wc -l ; pwd")
            )
        );
        assert_eq!((row.segs, row.pipes), (Some(3.0), Some(1.0)));
        assert_eq!(script.interp, "python3");
        assert_eq!(script.imports, ["json"]);
        assert_eq!(
            [script.bytes, script.reads, script.writes],
            [63.0, 1.0, 2.0]
        );
        assert_eq!(script.json, Some(true));
    }

    #[test]
    fn a_tool_end_is_read_back() {
        let done = read(
            &json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": "ls"}, "tool_response": {"stdout": "a\nb", "stderr": "no"}}),
        );
        let failed = read(
            &json!({"hook_event_name": "PostToolUseFailure", "tool_name": "Bash", "tool_input": {"command": "false"}, "error": "exit 1"}),
        );

        assert_eq!(
            (done.out, done.err, done.lines),
            (Some(3.0), Some(2.0), Some(2.0))
        );
        assert_eq!(failed.fail.as_deref(), Some("error: other"));
    }

    #[test]
    fn session_fields_are_read_back() {
        let start = read(
            &json!({"hook_event_name": "SessionStart", "source": "startup", "session_id": "s1"}),
        );
        let prompt =
            read(&json!({"hook_event_name": "UserPromptSubmit", "prompt": "overbridge watch: go"}));
        let notice =
            read(&json!({"hook_event_name": "Notification", "notification_type": "idle_prompt"}));
        let compact = read(&json!({"hook_event_name": "PreCompact", "trigger": "auto"}));
        let agent = read(
            &json!({"hook_event_name": "SubagentStart", "agent_id": "a1", "agent_type": "Explore"}),
        );

        assert_eq!(
            (start.session.as_deref(), start.source.as_deref()),
            (Some("s1"), Some("startup"))
        );
        assert_eq!((prompt.chars, prompt.auto), (Some(20.0), Some(true)));
        assert_eq!(notice.ntype.as_deref(), Some("idle_prompt"));
        assert_eq!(compact.trigger.as_deref(), Some("auto"));
        assert_eq!(
            (agent.agent.as_deref(), agent.atype.as_deref()),
            (Some("a1"), Some("Explore"))
        );
    }
}
