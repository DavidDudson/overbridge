//! Reads unified diff text (`git diff`, with or without `-M`) into files. Unknown lines are skipped.

use std::sync::LazyLock;

use regex::Regex;

use crate::types::{DiffLine, FileDiff, FileStatus, Hunk, LineKind};

static HUNK_HEADER: LazyLock<Regex> =
    LazyLock::new(|| compile(r"^@@ -([0-9]+)(?:,([0-9]+))? \+([0-9]+)(?:,([0-9]+))? @@"));

/// A character that could recolour or hide terminal output (control, bidi, zero-width). A trailing CR stays until render.
static UNSAFE_CHAR: LazyLock<Regex> = LazyLock::new(|| compile(r"[\p{Cc}\p{Cf}--[\t\r]]"));

#[expect(
    clippy::expect_used,
    reason = "both patterns are literals covered by the parse tests"
)]
fn compile(pattern: &str) -> Regex {
    Regex::new(pattern).expect("literal pattern compiles")
}

fn clean(line: &str) -> String {
    UNSAFE_CHAR.replace_all(line, "\u{fffd}").into_owned()
}

/// `Number.parseInt(s, 10)`: the leading digits, or nothing.
fn parse_int(text: &str) -> Option<i64> {
    let digits: String = text
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();

    digits.parse().ok()
}

fn count(found: Option<regex::Match<'_>>) -> i64 {
    found
        .and_then(|found| found.as_str().parse().ok())
        .unwrap_or(1)
}

fn number(found: Option<regex::Match<'_>>) -> usize {
    found
        .and_then(|found| found.as_str().parse().ok())
        .unwrap_or(0)
}

/// Reads unified diff text into files.
#[expect(
    clippy::too_many_lines,
    clippy::cognitive_complexity,
    reason = "one pass in the order of the original, so the two stay comparable"
)]
pub fn parse_diff(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let lines: Vec<&str> = text.split('\n').collect();
    let mut idx = 0;

    while let Some(line) = lines.get(idx).copied() {
        idx += 1;

        if let Some(rest) = line.strip_prefix("diff --git ") {
            let at = rest.find(" b/");
            let old_path = at.map_or(rest, |arg| rest.get(2..arg).unwrap_or(""));
            let path = at.map_or(rest, |arg| rest.get(arg + 3..).unwrap_or(""));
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

        if line.starts_with("new file mode") {
            file.status = FileStatus::Added;
        } else if line.starts_with("deleted file mode") {
            file.status = FileStatus::Deleted;
        } else if let Some(from) = line.strip_prefix("rename from ") {
            file.status = FileStatus::Renamed;
            from.clone_into(&mut file.old_path);
        } else if let Some(to) = line.strip_prefix("rename to ") {
            to.clone_into(&mut file.path);
        } else if let Some(sim) = line.strip_prefix("similarity index ") {
            file.similarity = parse_int(sim);
        } else if line.starts_with("old mode ") || line.starts_with("new mode ") {
            file.mode_change = true;
        } else if line.starts_with("Binary files ") || line.starts_with("GIT binary patch") {
            file.binary = true;
        } else if line.starts_with("--- ") && file.hunks.is_empty() {
            if line != "--- /dev/null" {
                let skip = if line.starts_with("--- a/") { 6 } else { 4 };
                line.get(skip..)
                    .unwrap_or("")
                    .clone_into(&mut file.old_path);
            }
        } else if line.starts_with("+++ ") && file.hunks.is_empty() {
            if line == "+++ /dev/null" {
                file.path.clone_from(&file.old_path);
            } else {
                let skip = if line.starts_with("+++ b/") { 6 } else { 4 };
                line.get(skip..).unwrap_or("").clone_into(&mut file.path);
            }
        } else if let Some(found) = HUNK_HEADER.captures(line) {
            let mut old_left = if found.get(2).is_none() {
                1
            } else {
                count(found.get(2))
            };
            let mut new_left = if found.get(4).is_none() {
                1
            } else {
                count(found.get(4))
            };
            let mut old_no = number(found.get(1));
            let mut new_no = number(found.get(3));
            let mut hunk = Hunk {
                header: line.to_owned(),
                lines: Vec::new(),
            };

            while (old_left > 0 || new_left > 0) && idx < lines.len() {
                let Some(right) = lines.get(idx).copied() else {
                    break;
                };
                let kind = right.chars().next().unwrap_or(' ');
                let body = clean(right.get(kind.len_utf8().min(right.len())..).unwrap_or(""));

                match kind {
                    ' ' => {
                        old_left -= 1;
                        new_left -= 1;
                        hunk.lines.push(DiffLine {
                            kind: LineKind::Context,
                            text: body,
                            no: new_no,
                        });
                        old_no += 1;
                        new_no += 1;
                    }
                    '-' => {
                        old_left -= 1;
                        hunk.lines.push(DiffLine {
                            kind: LineKind::Removed,
                            text: body,
                            no: old_no,
                        });
                        old_no += 1;
                    }
                    '+' => {
                        new_left -= 1;
                        hunk.lines.push(DiffLine {
                            kind: LineKind::Added,
                            text: body,
                            no: new_no,
                        });
                        new_no += 1;
                    }
                    '\\' => {}
                    _ => break,
                }
                idx += 1;
            }

            if lines.get(idx).is_some_and(|name| name.starts_with('\\')) {
                idx += 1;
            }
            file.hunks.push(hunk);
        }
    }

    files
}
