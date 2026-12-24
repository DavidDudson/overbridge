//! An agent's last tool calls, from the end of its history file.

use std::collections::HashMap;
use std::fs::File;
use std::io::{ErrorKind, Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use ob_sidebar::ToolCall;
use serde_json::Value;

/// Bytes read from a history file's end.
const TAIL_BYTES: u64 = 16 * 1024;

/// The tool name is from the hook payload: no control character may reach the terminal.
fn label(tool: &str, class: Option<&str>) -> String {
    let named = match class {
        Some(class) if !class.is_empty() && class != "other" => format!("{tool}:{class}"),
        _ => tool.to_owned(),
    };

    named.chars().filter(|ch| !ch.is_control()).collect()
}

/// A `PreToolUse` record of the agent is one call.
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

/// Newest first; a half-written line is skipped.
#[must_use]
pub fn parse_tool_calls(text: &str, count: usize) -> Vec<ToolCall> {
    text.split('\n')
        .rev()
        .filter_map(call_of)
        .take(count)
        .collect()
}

/// The last `TAIL_BYTES`, starting at a whole line.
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

/// Newest first.
///
/// No file is no calls; another read failure is none, which the card shows as unreadable.
#[must_use]
pub fn recent_tool_calls(file: &Path, count: usize) -> Option<Vec<ToolCall>> {
    match tail(file) {
        Ok(text) => Some(parse_tool_calls(&text, count)),
        Err(error) if error.kind() == ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

/// Mtime, size and inode.
type Stamp = (i64, i64, u64, u64);

/// Stamp, requested count and calls.
type Kept = (Stamp, usize, Vec<ToolCall>);

/// `recent_tool_calls`, re-reading only a changed file.
#[derive(Debug, Default)]
pub struct ToolCallCache {
    kept: HashMap<PathBuf, Kept>,
}

impl ToolCallCache {
    /// No file is no calls; any other failure is none.
    pub fn recent(&mut self, file: &Path, count: usize) -> Option<Vec<ToolCall>> {
        let meta = match std::fs::metadata(file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == ErrorKind::NotFound => return Some(Vec::new()),
            Err(_) => return None,
        };
        let stamp = (meta.mtime(), meta.mtime_nsec(), meta.size(), meta.ino());

        if let Some((seen, asked, calls)) = self.kept.get(file)
            && *seen == stamp
            && *asked == count
        {
            return Some(calls.clone());
        }

        let calls = recent_tool_calls(file, count)?;

        self.kept
            .insert(file.to_owned(), (stamp, count, calls.clone()));

        Some(calls)
    }
}
