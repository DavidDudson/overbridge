//! The last tool calls of a workspace's agent, read from the end of its history file (`recentToolCalls` in `src/history-tail.ts`).

use std::fs::File;
use std::io::{ErrorKind, Read as _, Seek as _, SeekFrom};
use std::path::Path;

use ob_sidebar::ToolCall;
use serde_json::Value;

/// How much of a history file's end is read for the last few tool calls.
const TAIL_BYTES: u64 = 16 * 1024;

/// A tool name comes from the agent's hook payload: no control character reaches the terminal.
fn label(tool: &str, class: Option<&str>) -> String {
    let named = match class {
        Some(class) if !class.is_empty() && class != "other" => format!("{tool}:{class}"),
        _ => tool.to_owned(),
    };

    named.chars().filter(|ch| !ch.is_control()).collect()
}

/// The tool call one history line records: a `PreToolUse` record of the agent is one call.
fn call_of(line: &str) -> Option<ToolCall> {
    let Value::Object(record) = serde_json::from_str(line).ok()? else {
        return None;
    };
    let text = |key: &str| record.get(key).and_then(Value::as_str);
    let tool = text("tool").filter(|tool| !tool.is_empty())?;
    let at = record.get("at").and_then(Value::as_f64)?;

    (text("kind") == Some("claude") && text("event") == Some("PreToolUse")).then(|| ToolCall {
        label: label(tool, text("cls")),
        at,
    })
}

/// The last `count` tool calls in history `text`, newest first. A half-written line is skipped.
#[must_use]
pub fn parse_tool_calls(text: &str, count: usize) -> Vec<ToolCall> {
    text.split('\n')
        .rev()
        .filter_map(call_of)
        .take(count)
        .collect()
}

/// The tail of `file`: its last `TAIL_BYTES`, from the first whole line when the file is longer.
fn tail(file: &Path) -> std::io::Result<String> {
    let mut open = File::open(file)?;
    let size = open.metadata()?.len();
    let len = size.min(TAIL_BYTES);
    let mut bytes = Vec::new();

    open.seek(SeekFrom::Start(size.saturating_sub(len)))?;
    open.take(len).read_to_end(&mut bytes)?;

    let text = String::from_utf8_lossy(&bytes).into_owned();

    if size > len {
        Ok(text
            .split_once('\n')
            .map_or(text.as_str(), |(_cut, rest)| rest)
            .to_owned())
    } else {
        Ok(text)
    }
}

/// The last `count` tool calls from the end of the history `file`, newest first.
///
/// No file is no calls; any other read failure is none, as the card says they are unreadable.
#[must_use]
pub fn recent_tool_calls(file: &Path, count: usize) -> Option<Vec<ToolCall>> {
    match tail(file) {
        Ok(text) => Some(parse_tool_calls(&text, count)),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}
