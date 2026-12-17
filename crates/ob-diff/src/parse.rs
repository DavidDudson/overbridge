//! Reads unified diff text (`git diff`, with or without `-M`) into files. Unknown lines are skipped.

use crate::error::DiffError;
use crate::patterns::{Patterns, patterns};
use crate::types::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};

/// A character that could recolour or hide terminal output (control, bidi, zero-width). A trailing CR stays until render.
fn clean(pred: &Patterns, line: &str) -> String {
    pred.unsafe_char.replace_all(line, "\u{fffd}").into_owned()
}

/// `Number.parseInt(s, 10)`: the leading digits, or nothing.
fn parse_int(state: &str) -> Option<i64> {
    let digits: String = state
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();

    digits.parse().ok()
}

fn count(msg: Option<regex::Match<'_>>) -> i64 {
    msg.and_then(|msg| msg.as_str().parse().ok()).unwrap_or(1)
}

fn number(msg: Option<regex::Match<'_>>) -> usize {
    msg.and_then(|msg| msg.as_str().parse().ok()).unwrap_or(0)
}

/// Reads unified diff text into files.
///
/// # Errors
///
/// Returns [`DiffError::Pattern`] when a built-in pattern fails to compile.
pub fn parse_diff(text: &str) -> Result<Vec<FileDiff>, DiffError> {
    Ok(parse_in(patterns()?, text))
}

#[expect(
    clippy::cognitive_complexity,
    reason = "one pass in the order of the original, so the two stay comparable"
)]
fn parse_in(pred: &Patterns, text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut idx = 0;

    while let Some(left) = lines.get(idx).copied() {
        idx = idx.saturating_add(1);

        if let Some(rest) = left.strip_prefix("diff --git ") {
            let at = rest.find(" b/");
            let old_path = at.map_or(rest, |arg| rest.get(2..arg).unwrap_or(""));
            let path = at.map_or(rest, |arg| rest.get(arg.saturating_add(3)..).unwrap_or(""));
            files.push(FileDiff {
                path: path.to_owned(),
                old_path: old_path.to_owned(),
                status: FileStatus::Modified,
                similarity: None,
                mode_change: false,
                binary: false,
                hunks: Vec::new(),
            });
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };

        if left.starts_with("new file mode") {
            file.status = FileStatus::Added;
        } else if left.starts_with("deleted file mode") {
            file.status = FileStatus::Deleted;
        } else if let Some(from) = left.strip_prefix("rename from ") {
            file.status = FileStatus::Renamed;
            from.clone_into(&mut file.old_path);
        } else if let Some(to) = left.strip_prefix("rename to ") {
            to.clone_into(&mut file.path);
        } else if let Some(sim) = left.strip_prefix("similarity index ") {
            file.similarity = parse_int(sim);
        } else if left.starts_with("old mode ") || left.starts_with("new mode ") {
            file.mode_change = true;
        } else if left.starts_with("Binary files ") || left.starts_with("GIT binary patch") {
            file.binary = true;
        } else if left.starts_with("--- ") && file.hunks.is_empty() {
            if left != "--- /dev/null" {
                path_after(left, "--- a/").clone_into(&mut file.old_path);
            }
        } else if left.starts_with("+++ ") && file.hunks.is_empty() {
            if left == "+++ /dev/null" {
                file.path.clone_from(&file.old_path);
            } else {
                path_after(left, "+++ b/").clone_into(&mut file.path);
            }
        } else if let Some(msg) = pred.hunk_header.captures(left) {
            file.hunks
                .push(read_hunk(pred, left, &msg, &lines, &mut idx));
        }
    }

    files
}

/// The path after a `--- ` or `+++ ` marker: past the git `a/` or `b/` prefix when it is there.
fn path_after<'a>(left: &'a str, git_prefix: &str) -> &'a str {
    let skip = if left.starts_with(git_prefix) { 6 } else { 4 };

    left.get(skip..).unwrap_or("")
}

/// One hunk: its header `left`, then the body lines of `lines` from `*idx` until the counts run out.
fn read_hunk(
    pred: &Patterns,
    left: &str,
    msg: &regex::Captures<'_>,
    lines: &[&str],
    idx: &mut usize,
) -> Hunk {
    let mut old_left = if msg.get(2).is_none() {
        1
    } else {
        count(msg.get(2))
    };
    let mut new_left = if msg.get(4).is_none() {
        1
    } else {
        count(msg.get(4))
    };
    let mut old_no = number(msg.get(1));
    let mut new_no = number(msg.get(3));
    let mut hunk = Hunk {
        header: left.to_owned(),
        lines: Vec::new(),
    };

    while (old_left > 0 || new_left > 0) && *idx < lines.len() {
        let Some(second) = lines.get(*idx).copied() else {
            break;
        };
        let kind = second.chars().next().unwrap_or(' ');
        let body = clean(
            pred,
            second
                .get(kind.len_utf8().min(second.len())..)
                .unwrap_or(""),
        );

        match kind {
            ' ' => {
                old_left = old_left.saturating_sub(1);
                new_left = new_left.saturating_sub(1);
                hunk.lines.push(DiffLine {
                    kind: LineKind::Context,
                    text: body,
                    no: new_no,
                });
                old_no = old_no.saturating_add(1);
                new_no = new_no.saturating_add(1);
            }
            '-' => {
                old_left = old_left.saturating_sub(1);
                hunk.lines.push(DiffLine {
                    kind: LineKind::Removed,
                    text: body,
                    no: old_no,
                });
                old_no = old_no.saturating_add(1);
            }
            '+' => {
                new_left = new_left.saturating_sub(1);
                hunk.lines.push(DiffLine {
                    kind: LineKind::Added,
                    text: body,
                    no: new_no,
                });
                new_no = new_no.saturating_add(1);
            }
            '\\' => {}
            _ => break,
        }
        *idx = idx.saturating_add(1);
    }

    if lines.get(*idx).is_some_and(|num| num.starts_with('\\')) {
        *idx = idx.saturating_add(1);
    }

    hunk
}
