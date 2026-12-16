//! The running subagents of a workspace: one marker file each, written by the SubagentStart/Stop hooks.

use std::path::Path;
use std::time::UNIX_EPOCH;

use crate::usage::SubagentNode;

/// A marker older than this is a leak: its `SubagentStop` never ran.
pub const SUBAGENT_MAX_MS: f64 = 6.0 * 3_600_000.0;

/// `^[\w.:-]{1,64}$`.
fn is_tool_name(text: &str) -> bool {
    (1..=64).contains(&text.chars().count())
        && text
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '.' | ':' | '-'))
}

/// The running subagents in marker dir `dir`, oldest first, ignoring leaked markers. A marker removed while
/// listing, or an unreadable directory, is skipped.
#[must_use]
pub fn list_subagents(dir: &Path, now_ms: f64) -> Vec<SubagentNode> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<SubagentNode> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let id = entry.file_name().to_str()?.to_owned();
            let modified = entry
                .metadata()
                .ok()?
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .ok()?;
            let started_ms = modified.as_secs_f64() * 1000.0;
            let text = std::fs::read_to_string(entry.path()).ok()?;
            let kind = text.trim();
            (now_ms - started_ms < SUBAGENT_MAX_MS).then(|| SubagentNode {
                id,
                kind: if is_tool_name(kind) {
                    kind.to_owned()
                } else {
                    String::new()
                },
                started_ms,
            })
        })
        .collect();
    out.sort_by(|left, right| {
        left.started_ms
            .total_cmp(&right.started_ms)
            .then_with(|| left.id.cmp(&right.id))
    });
    out
}
