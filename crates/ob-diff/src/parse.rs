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
fn parse_int(s: &str) -> Option<i64> {
    let digits: String = s
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();

    digits.parse().ok()
}

fn count(m: Option<regex::Match<'_>>) -> i64 {
    m.and_then(|m| m.as_str().parse().ok()).unwrap_or(1)
}

fn number(m: Option<regex::Match<'_>>) -> usize {
    m.and_then(|m| m.as_str().parse().ok()).unwrap_or(0)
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
    let mut i = 0;

    while let Some(l) = lines.get(i).copied() {
        i += 1;

        if let Some(rest) = l.strip_prefix("diff --git ") {
            let at = rest.find(" b/");
            let old_path = at.map_or(rest, |a| rest.get(2..a).unwrap_or(""));
            let path = at.map_or(rest, |a| rest.get(a + 3..).unwrap_or(""));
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

        if l.starts_with("new file mode") {
            file.status = FileStatus::Added;
        } else if l.starts_with("deleted file mode") {
            file.status = FileStatus::Deleted;
        } else if let Some(from) = l.strip_prefix("rename from ") {
            file.status = FileStatus::Renamed;
            from.clone_into(&mut file.old_path);
        } else if let Some(to) = l.strip_prefix("rename to ") {
            to.clone_into(&mut file.path);
        } else if let Some(sim) = l.strip_prefix("similarity index ") {
            file.similarity = parse_int(sim);
        } else if l.starts_with("old mode ") || l.starts_with("new mode ") {
            file.mode_change = true;
        } else if l.starts_with("Binary files ") || l.starts_with("GIT binary patch") {
            file.binary = true;
        } else if l.starts_with("--- ") && file.hunks.is_empty() {
            if l != "--- /dev/null" {
                let skip = if l.starts_with("--- a/") { 6 } else { 4 };
                l.get(skip..).unwrap_or("").clone_into(&mut file.old_path);
            }
        } else if l.starts_with("+++ ") && file.hunks.is_empty() {
            if l == "+++ /dev/null" {
                file.path.clone_from(&file.old_path);
            } else {
                let skip = if l.starts_with("+++ b/") { 6 } else { 4 };
                l.get(skip..).unwrap_or("").clone_into(&mut file.path);
            }
        } else if let Some(m) = HUNK_HEADER.captures(l) {
            let mut old_left = if m.get(2).is_none() {
                1
            } else {
                count(m.get(2))
            };
            let mut new_left = if m.get(4).is_none() {
                1
            } else {
                count(m.get(4))
            };
            let mut old_no = number(m.get(1));
            let mut new_no = number(m.get(3));
            let mut hunk = Hunk {
                header: l.to_owned(),
                lines: Vec::new(),
            };

            while (old_left > 0 || new_left > 0) && i < lines.len() {
                let Some(b) = lines.get(i).copied() else {
                    break;
                };
                let kind = b.chars().next().unwrap_or(' ');
                let body = clean(b.get(kind.len_utf8().min(b.len())..).unwrap_or(""));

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
                i += 1;
            }

            if lines.get(i).is_some_and(|n| n.starts_with('\\')) {
                i += 1;
            }
            file.hunks.push(hunk);
        }
    }

    files
}
