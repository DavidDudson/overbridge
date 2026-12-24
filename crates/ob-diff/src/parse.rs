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

fn new_file(rest: &str) -> FileDiff {
    let at = rest.find(" b/");
    let old_path = at.map_or(rest, |arg| rest.get(2..arg).unwrap_or(""));
    let path = at.map_or(rest, |arg| rest.get(arg.saturating_add(3)..).unwrap_or(""));

    FileDiff {
        path: path.to_owned(),
        old_path: old_path.to_owned(),
        status: FileStatus::Modified,
        similarity: None,
        mode_change: false,
        notes: Vec::new(),
        binary: false,
        hunks: Vec::new(),
    }
}

/// Applies an extended header line (mode, rename, binary, `---`, `+++`) to its file; `false` when the line is not one.
fn file_header(file: &mut FileDiff, left: &str) -> bool {
    meta_header(file, left) || path_header(file, left)
}

/// The mode, rename, similarity and binary lines of an extended header.
fn meta_header(file: &mut FileDiff, left: &str) -> bool {
    if let Some(mode) = left.strip_prefix("new file mode") {
        file.status = FileStatus::Added;
        note_mode(file, left, mode);
    } else if let Some(mode) = left.strip_prefix("deleted file mode") {
        file.status = FileStatus::Deleted;
        note_mode(file, left, mode);
    } else if let Some(from) = left.strip_prefix("rename from ") {
        file.status = FileStatus::Renamed;
        from.clone_into(&mut file.old_path);
    } else if let Some(to) = left.strip_prefix("rename to ") {
        to.clone_into(&mut file.path);
    } else if let Some(sim) = left.strip_prefix("similarity index ") {
        file.similarity = parse_int(sim);
    } else if left.starts_with("old mode ") || left.starts_with("new mode ") {
        file.mode_change = true;
        file.notes.push(left.to_owned());
    } else if left.starts_with("Binary files ") || left.starts_with("GIT binary patch") {
        file.binary = true;
    } else {
        return false;
    }

    true
}

/// Notes a new or deleted file that is not a plain one: an executable, a symlink or a submodule.
fn note_mode(file: &mut FileDiff, line: &str, mode: &str) {
    if mode.trim() != "100644" {
        file.notes.push(line.to_owned());
    }
}

/// Which side of a hunk ends without a newline, when only one does: `\ No newline` follows that side's last line.
fn missing_newline(lines: &[&str]) -> Option<&'static str> {
    let after = |kind: char| {
        lines.windows(2).any(
            |pair| matches!(pair, [line, next] if line.starts_with(kind) && next.starts_with('\\')),
        )
    };

    match (after('-'), after('+')) {
        (true, false) => Some("no newline at end of old file"),
        (false, true) => Some("no newline at end of new file"),
        _ => None,
    }
}

/// The `---` and `+++` lines, only before the first hunk.
fn path_header(file: &mut FileDiff, left: &str) -> bool {
    if left.starts_with("--- ") && file.hunks.is_empty() {
        if left != "--- /dev/null" {
            let skip = if left.starts_with("--- a/") { 6 } else { 4 };
            path_of(left, skip).clone_into(&mut file.old_path);
        }
    } else if left.starts_with("+++ ") && file.hunks.is_empty() {
        if left == "+++ /dev/null" {
            file.path.clone_from(&file.old_path);
        } else {
            let skip = if left.starts_with("+++ b/") { 6 } else { 4 };
            path_of(left, skip).clone_into(&mut file.path);
        }
    } else {
        return false;
    }

    true
}

/// The path of a `---` or `+++` line. Git ends one that holds a space with a tab.
fn path_of(line: &str, skip: usize) -> &str {
    let path = line.get(skip..).unwrap_or("");
    path.strip_suffix('\t').unwrap_or(path)
}

/// Reads the body of the hunk whose header `msg` matched, from `lines[*idx]`, and leaves `*idx` past it.
fn read_hunk(
    pred: &Patterns,
    lines: &[&str],
    idx: &mut usize,
    msg: &regex::Captures<'_>,
    header: &str,
) -> Hunk {
    let mut at = *idx;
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
        header: header.to_owned(),
        lines: Vec::new(),
    };

    while (old_left > 0 || new_left > 0) && at < lines.len() {
        let Some(second) = lines.get(at).copied() else {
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
        at = at.saturating_add(1);
    }

    if lines.get(at).is_some_and(|num| num.starts_with('\\')) {
        at = at.saturating_add(1);
    }
    *idx = at;

    hunk
}

fn parse_in(pred: &Patterns, text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut idx = 0;

    while let Some(left) = lines.get(idx).copied() {
        idx = idx.saturating_add(1);

        if let Some(rest) = left.strip_prefix("diff --git ") {
            files.push(new_file(rest));
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };

        if file_header(file, left) {
            continue;
        }

        if let Some(msg) = pred.hunk_header.captures(left) {
            let start = idx;

            file.hunks
                .push(read_hunk(pred, &lines, &mut idx, &msg, left));
            let body = lines.get(start..idx).unwrap_or_default();

            file.notes.extend(missing_newline(body).map(str::to_owned));
        }
    }

    files
}
