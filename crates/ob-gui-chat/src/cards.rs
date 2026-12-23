//! One finished tool call as a card, and an edit card's patch.

use ob_diff::{Hunk, LineKind, parse_diff};
use ob_gui_api::Token;
use ob_gui_views::{Span, ViewLine};
use serde_json::Value;

/// The tools whose response carries a patch.
const EDIT_TOOLS: [&str; 3] = ["Edit", "Write", "MultiEdit"];

/// The input fields that say what a tool call acted on, best first.
const SUMMARY_KEYS: [&str; 5] = ["file_path", "path", "pattern", "command", "url"];

/// One tool call, as the agent hook reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCall {
    /// The call's id.
    pub id: String,
    /// The tool's name.
    pub name: String,
    /// The tool's input.
    pub input: Value,
    /// The tool's response; `None` while the call runs.
    pub response: Option<Value>,
    /// Whether the call failed.
    pub failed: bool,
}

/// How far a call got.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// No response yet.
    Running,
    /// Answered.
    Done,
    /// Answered with a failure.
    Failed,
}

/// The change an edit call made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    /// Absolute path of the edited file.
    pub path: String,
    /// The path shown: relative to the workspace when inside it.
    pub shown: String,
    /// The hunks of this call alone.
    pub hunks: Vec<Hunk>,
    /// Added lines.
    pub added: usize,
    /// Deleted lines.
    pub deleted: usize,
}

/// A tool call as the chat shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Card {
    /// The call's id.
    pub id: String,
    /// The tool's name.
    pub tool: String,
    /// What the call acted on: its first line, without control characters.
    pub summary: String,
    /// How far the call got.
    pub state: State,
    /// The patch, for an edit that changed something.
    pub edit: Option<Edit>,
}

pub(crate) fn field<'json>(value: &'json Value, key: &str) -> Option<&'json str> {
    value.get(key)?.as_str()
}

fn count(value: &Value, key: &str) -> Option<u64> {
    value.get(key)?.as_u64()
}

/// The lines of one `structuredPatch` hunk under its header; `None` when it is not well formed.
fn hunk_text(hunk: &Value) -> Option<Vec<String>> {
    let lines = hunk.get("lines")?.as_array()?;
    let header = format!(
        "@@ -{},{} +{},{} @@",
        count(hunk, "oldStart")?,
        count(hunk, "oldLines")?,
        count(hunk, "newStart")?,
        count(hunk, "newLines")?
    );
    let mut out = vec![header];
    out.extend(lines.iter().filter_map(Value::as_str).map(str::to_owned));

    Some(out)
}

/// A created file has no hunks: its whole content is the change.
fn created_text(content: Option<&str>) -> Vec<String> {
    let Some(text) = content.filter(|text| !text.is_empty()) else {
        return Vec::new();
    };
    let lines: Vec<&str> = text
        .strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .collect();
    let mut out = vec![format!("@@ -0,0 +1,{} @@", lines.len())];
    out.extend(lines.iter().map(|line| format!("+{line}")));

    out
}

/// The unified diff of one edit call under `rel`; `None` when there is nothing to show.
fn patch_text(rel: &str, created: bool, response: &Value) -> Option<String> {
    let hunks = response
        .get("structuredPatch")
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let mut body: Vec<String> = hunks.iter().filter_map(hunk_text).flatten().collect();
    if body.is_empty() && created {
        body = created_text(field(response, "content"));
    }
    if body.is_empty() {
        return None;
    }
    let mut out = vec![format!("diff --git a/{rel} b/{rel}")];
    if created {
        out.push("new file mode 100644".to_owned());
        out.push("--- /dev/null".to_owned());
    } else {
        out.push(format!("--- a/{rel}"));
    }
    out.push(format!("+++ b/{rel}"));
    out.extend(body);
    out.push(String::new());

    Some(out.join("\n"))
}

/// `path` relative to `root` when inside it, else without its leading slashes.
fn shown_path(root: &str, path: &str) -> String {
    let inside = path
        .strip_prefix(root.trim_end_matches('/'))
        .and_then(|rest| rest.strip_prefix('/'));

    inside
        .unwrap_or_else(|| path.trim_start_matches('/'))
        .to_owned()
}

fn edit_of(call: &ToolCall, root: &str) -> Option<Edit> {
    if !EDIT_TOOLS.contains(&call.name.as_str()) || call.failed {
        return None;
    }
    let response = call.response.as_ref()?;
    let path = field(response, "filePath").or_else(|| field(&call.input, "file_path"))?;
    if !path.starts_with('/') || path.chars().any(char::is_control) {
        return None;
    }
    let shown = shown_path(root, path);
    let created = field(response, "type") == Some("create");
    let text = patch_text(&shown, created, response)?;
    let hunks = parse_diff(&text).ok()?.into_iter().next()?.hunks;
    let kinds = || {
        hunks
            .iter()
            .flat_map(|hunk| hunk.lines.iter().map(|line| line.kind))
    };
    let added = kinds().filter(|kind| *kind == LineKind::Added).count();
    let deleted = kinds().filter(|kind| *kind == LineKind::Removed).count();

    Some(Edit {
        path: path.to_owned(),
        shown,
        hunks,
        added,
        deleted,
    })
}

pub(crate) fn summary_of(input: &Value) -> String {
    let text = SUMMARY_KEYS
        .iter()
        .find_map(|key| field(input, key))
        .unwrap_or_default();

    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|ch| !ch.is_control())
        .collect()
}

/// The card of `call`; `root` is the workspace folder, so paths inside it show relative.
#[must_use]
pub fn card(call: &ToolCall, root: &str) -> Card {
    let state = match (&call.response, call.failed) {
        (_, true) => State::Failed,
        (None, false) => State::Running,
        (Some(_), false) => State::Done,
    };
    let edit = edit_of(call, root);
    let summary = edit
        .as_ref()
        .map_or_else(|| summary_of(&call.input), |edit| edit.shown.clone());

    Card {
        id: call.id.clone(),
        tool: call.name.clone(),
        summary,
        state,
        edit,
    }
}

const fn marker(card: &Card, open: bool) -> &'static str {
    match (&card.edit, open) {
        (None, _) => "  ",
        (Some(_), true) => "v ",
        (Some(_), false) => "> ",
    }
}

/// The header line of a card.
pub(crate) fn header_line(card: &Card, open: bool) -> ViewLine {
    let mut spans = vec![
        Span::new(marker(card, open), Token::InkMuted),
        Span::new(card.tool.as_str(), Token::InkBright),
        Span::new(format!(" {}", card.summary), Token::Ink),
    ];
    match card.state {
        State::Running => spans.push(Span::new("  running", Token::StatusRunning)),
        State::Failed => spans.push(Span::new("  failed", Token::StatusFailed)),
        State::Done => {}
    }
    if let Some(edit) = &card.edit {
        spans.push(Span::new(format!(" +{}", edit.added), Token::StatusDone));
        spans.push(Span::new(
            format!(" -{}", edit.deleted),
            Token::StatusFailed,
        ));
    }

    ViewLine {
        spans,
        selected: false,
    }
}

/// The header line of one hunk.
pub(crate) fn hunk_header_line(hunk: &Hunk) -> ViewLine {
    ViewLine::plain(format!("    {}", hunk.header), Token::InkBright)
}

/// The lines of one hunk's body, each with its diff sign.
pub(crate) fn hunk_body_lines(hunk: &Hunk) -> Vec<ViewLine> {
    hunk.lines
        .iter()
        .map(|line| {
            let (sign, token) = match line.kind {
                LineKind::Added => ('+', Token::StatusDone),
                LineKind::Removed => ('-', Token::StatusFailed),
                LineKind::Context => (' ', Token::InkMuted),
            };

            ViewLine::plain(format!("    {sign}{}", line.text), token)
        })
        .collect()
}

/// The card as lines: its header, and for an open edit each hunk's header and body.
#[must_use]
pub fn card_lines(card: &Card, open: bool) -> Vec<ViewLine> {
    let mut out = vec![header_line(card, open)];
    if let (true, Some(edit)) = (open, &card.edit) {
        for hunk in &edit.hunks {
            out.push(hunk_header_line(hunk));
            out.extend(hunk_body_lines(hunk));
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    const ROOT: &str = "/ws/demo";

    fn call(name: &str, input: Value, response: Option<Value>) -> ToolCall {
        ToolCall {
            id: format!("id-{name}"),
            name: name.to_owned(),
            input,
            response,
            failed: false,
        }
    }

    fn edit_call() -> ToolCall {
        call(
            "Edit",
            json!({ "file_path": "/ws/demo/src/a.rs" }),
            Some(json!({
                "filePath": "/ws/demo/src/a.rs",
                "structuredPatch": [{
                    "oldStart": 3, "oldLines": 2, "newStart": 3, "newLines": 3,
                    "lines": [" keep", "-old", "+new", "+more"]
                }]
            })),
        )
    }

    fn texts(lines: &[ViewLine]) -> Vec<String> {
        lines.iter().map(ViewLine::text).collect()
    }

    #[test]
    fn an_edit_card_shows_its_own_hunks_relative_to_the_workspace() {
        let made = card(&edit_call(), ROOT);

        assert_eq!(made.summary, "src/a.rs");
        assert_eq!(texts(&card_lines(&made, false)), ["> Edit src/a.rs +2 -1"]);
        assert_eq!(
            texts(&card_lines(&made, true)),
            [
                "v Edit src/a.rs +2 -1",
                "    @@ -3,2 +3,3 @@",
                "     keep",
                "    -old",
                "    +new",
                "    +more",
            ]
        );
    }

    #[test]
    fn a_write_that_created_a_file_shows_its_whole_content_as_added() {
        let write = call(
            "Write",
            json!({ "file_path": "/elsewhere/n.txt" }),
            Some(json!({
                "type": "create", "filePath": "/elsewhere/n.txt",
                "content": "one\ntwo\n", "structuredPatch": []
            })),
        );
        let made = card(&write, ROOT);

        assert_eq!(made.summary, "elsewhere/n.txt");
        assert_eq!(
            texts(&card_lines(&made, true)),
            [
                "v Write elsewhere/n.txt +2 -0",
                "    @@ -0,0 +1,2 @@",
                "    +one",
                "    +two"
            ]
        );
    }

    #[test]
    fn other_calls_state_their_target_and_how_far_they_got() {
        let running = call("Bash", json!({ "command": "cargo test\nthen more" }), None);
        let mut failed = call(
            "Read",
            json!({ "file_path": "/ws/demo/x" }),
            Some(json!({})),
        );
        failed.failed = true;
        let bare = call("Task", json!({}), Some(json!({})));

        assert_eq!(
            texts(&[
                header_line(&card(&running, ROOT), false),
                header_line(&card(&failed, ROOT), false),
                header_line(&card(&bare, ROOT), false),
            ]),
            [
                "  Bash cargo test  running",
                "  Read /ws/demo/x  failed",
                "  Task "
            ]
        );
    }

    #[test]
    fn an_edit_with_nothing_to_show_has_no_patch() {
        let mut failed = edit_call();
        failed.failed = true;
        let empty = call(
            "Edit",
            json!({ "file_path": "/ws/demo/a" }),
            Some(json!({ "structuredPatch": [] })),
        );
        let forged = call(
            "Edit",
            json!({ "file_path": "/ws/demo/a\n+++ b/x" }),
            Some(json!({ "structuredPatch": [{
                "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-a", "+b"]
            }] })),
        );
        let relative = call(
            "Edit",
            json!({ "file_path": "a" }),
            Some(json!({ "structuredPatch": [{
                "oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-a", "+b"]
            }] })),
        );

        let edits: Vec<Option<Edit>> = [failed, empty, forged, relative]
            .iter()
            .map(|each| card(each, ROOT).edit)
            .collect();
        assert_eq!(edits, [None, None, None, None]);
    }
}
