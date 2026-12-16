//! What each edit changed, for the diff buttons: `recordEdit` of `src/edit-patches.ts`, into `<meta>/diff-panel/<ws>.edits.jsonl`.

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::util::str_field;

/// The file is cut to its newest half past this size.
const MAX_BYTES: u64 = 1_000_000;

const TOOLS: &[&str] = &["Edit", "Write", "MultiEdit"];

fn number(v: &Value, key: &str) -> Option<i64> {
    v.get(key)?.as_i64()
}

/// `patchText`: the hunks of a `structuredPatch` as unified diff text, or `None` when there is nothing to show.
fn patch_text(rel: &str, created: bool, hunks: &[Value], content: Option<&str>) -> Option<String> {
    let mut body: Vec<String> = Vec::new();

    for hunk in hunks {
        let Some(lines) = hunk.get("lines").and_then(Value::as_array) else {
            continue;
        };
        let (Some(os), Some(ol), Some(ns), Some(nl)) = (
            number(hunk, "oldStart"),
            number(hunk, "oldLines"),
            number(hunk, "newStart"),
            number(hunk, "newLines"),
        ) else {
            continue;
        };

        body.push(format!("@@ -{os},{ol} +{ns},{nl} @@"));
        body.extend(lines.iter().filter_map(Value::as_str).map(str::to_owned));
    }

    if body.is_empty()
        && created
        && let Some(content) = content.filter(|c| !c.is_empty())
    {
        let text = content.strip_suffix('\n').unwrap_or(content);
        let lines: Vec<&str> = text.split('\n').collect();

        body.push(format!("@@ -0,0 +1,{} @@", lines.len()));
        body.extend(lines.iter().map(|l| format!("+{l}")));
    }

    if body.is_empty() {
        return None;
    }

    let mut out: Vec<String> = vec![format!("diff --git a/{rel} b/{rel}")];

    if created {
        out.push("new file mode 100644".into());
        out.push("--- /dev/null".into());
    } else {
        out.push(format!("--- a/{rel}"));
    }

    out.push(format!("+++ b/{rel}"));
    out.extend(body);
    out.push(String::new());

    Some(out.join("\n"))
}

/// `path` relative to `base` the way `path.relative` gives it when `path` is inside; else `path` without its leading slashes.
fn relative_or_stripped(base: &Path, path: &Path) -> String {
    match path.strip_prefix(base) {
        Ok(rel) => rel.to_string_lossy().into_owned(),
        Err(_) => path.to_string_lossy().trim_start_matches('/').to_owned(),
    }
}

/// The record for one finished edit call: id, absolute path and its unified diff.
pub(crate) fn edit_record(root: &Path, ws: &str, input: &Value) -> Option<Value> {
    let tool = str_field(input, "tool_name").filter(|t| TOOLS.contains(t))?;
    let id = str_field(input, "tool_use_id").filter(|i| !i.is_empty())?;
    let response = input.get("tool_response").filter(|r| r.is_object())?;
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let path = str_field(response, "filePath")
        .filter(|p| !p.is_empty())
        .or_else(|| str_field(tool_input, "file_path").filter(|p| !p.is_empty()))
        .filter(|p| p.starts_with('/'))?;
    let rel = relative_or_stripped(&root.join(ws), Path::new(path));
    let hunks: &[Value] = response
        .get("structuredPatch")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice);
    let diff = patch_text(
        &rel,
        str_field(response, "type") == Some("create"),
        hunks,
        str_field(response, "content"),
    )?;
    let mut record = Map::new();

    record.insert("id".into(), id.into());
    record.insert("path".into(), path.into());
    record.insert("patch".into(), diff.into());
    let _ = tool;

    Some(Value::Object(record))
}

fn cut_to_newest_half(file: &Path) -> std::io::Result<()> {
    let text = fs::read_to_string(file)?;
    let lines: Vec<&str> = text.split('\n').filter(|l| !l.is_empty()).collect();
    let kept = lines.get(lines.len() / 2..).unwrap_or_default().join("\n");
    let tmp = PathBuf::from(format!("{}.{}.tmp", file.display(), std::process::id()));
    let mut out = OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;

    out.write_all(format!("{kept}\n").as_bytes())?;
    fs::rename(&tmp, file).inspect_err(|_| drop(fs::remove_file(&tmp)))
}

/// Record the edit a finished `Edit`, `Write` or `MultiEdit` call made; nothing for any other call.
pub(crate) fn record(root: &Path, meta: &Path, ws: &str, input: &Value) -> std::io::Result<()> {
    let Some(record) = edit_record(root, ws, input) else {
        return Ok(());
    };
    let dir = meta.join("diff-panel");
    let file = dir.join(format!("{ws}.edits.jsonl"));

    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&file)?
        .write_all(format!("{record}\n").as_bytes())?;

    if fs::metadata(&file).is_ok_and(|m| m.len() > MAX_BYTES) {
        drop(cut_to_newest_half(&file));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    fn call(response: &Value) -> Value {
        json!({"tool_name": "Edit", "tool_use_id": "t1", "tool_input": {"file_path": "/r/ws/a.txt"}, "tool_response": response})
    }

    #[test]
    fn an_edit_inside_the_workspace_is_a_relative_diff() {
        let input = call(
            &json!({"filePath": "/r/ws/a.txt", "structuredPatch": [{"oldStart": 1, "oldLines": 1, "newStart": 1, "newLines": 1, "lines": ["-a", "+b"]}]}),
        );
        let record = edit_record(Path::new("/r"), "ws", &input).unwrap();

        assert_eq!(
            record["patch"],
            "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,1 +1,1 @@\n-a\n+b\n"
        );
        assert_eq!(record["path"], "/r/ws/a.txt");
    }

    #[test]
    fn a_created_file_without_hunks_is_all_additions() {
        let input =
            call(&json!({"filePath": "/r/ws/n.txt", "type": "create", "content": "x\ny\n"}));
        let record = edit_record(Path::new("/r"), "ws", &input).unwrap();

        assert_eq!(
            record["patch"],
            "diff --git a/n.txt b/n.txt\nnew file mode 100644\n--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1,2 @@\n+x\n+y\n"
        );
    }

    #[test]
    fn a_path_outside_the_workspace_loses_its_leading_slash() {
        let input = call(
            &json!({"filePath": "/etc/h", "structuredPatch": [{"oldStart": 1, "oldLines": 0, "newStart": 1, "newLines": 1, "lines": ["+h"]}]}),
        );

        assert!(
            edit_record(Path::new("/r"), "ws", &input).unwrap()["patch"]
                .as_str()
                .unwrap()
                .starts_with("diff --git a/etc/h b/etc/h\n")
        );
    }

    #[test]
    fn a_call_that_changed_nothing_records_nothing() {
        assert_eq!(
            edit_record(
                Path::new("/r"),
                "ws",
                &call(&json!({"filePath": "/r/ws/a.txt"}))
            ),
            None
        );
    }
}
