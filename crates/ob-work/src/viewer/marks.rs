//! The review feedback held for the workspace's PR, shown above each file it names and counted on the file list
//! (`src/review-marks.ts`).

use std::path::Path;

use crate::review::held::{Read, Severity, read_held};

use super::term::{RESET, dim, fit};

const RED: &str = "\u{1b}[31m";
const YELLOW: &str = "\u{1b}[33m";

/// One held finding, as far as the viewer shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mark {
    pub(super) file: String,
    pub(super) line: i64,
    pub(super) severity: Severity,
    /// Whether the review sends it; the user toggles it.
    pub(super) keep: bool,
    pub(super) summary: String,
}

/// The findings held for `ws`; none when nothing is held.
pub(super) fn held(meta: &Path, ws: &str) -> Vec<Mark> {
    match read_held(meta, ws) {
        Read::Held(held) => held
            .findings
            .into_iter()
            .map(|found| Mark {
                file: found.file,
                line: found.line,
                severity: found.severity,
                keep: found.keep,
                summary: found.summary,
            })
            .collect(),
        Read::NotHeld | Read::Declined => Vec::new(),
    }
}

/// The held findings of one file as rows: ◆ when the finding will be sent, ◇ when it was toggled off.
pub(super) fn rows(marks: &[Mark], path: &str, width: usize) -> Vec<String> {
    let mut mine: Vec<&Mark> = marks.iter().filter(|mark| mark.file == path).collect();

    mine.sort_by_key(|mark| mark.line);

    mine.into_iter()
        .map(|mark| {
            let (label, color) = match mark.severity {
                Severity::ChangeRequested => ("change", RED),
                Severity::Nit => ("nit", YELLOW),
                Severity::Future => ("later", ""),
            };
            let text = fit(
                &format!(
                    "{} L{} {label}: {}",
                    if mark.keep { "\u{25c6}" } else { "\u{25c7}" },
                    mark.line,
                    mark.summary
                ),
                width,
            );

            if !mark.keep {
                return dim(&text);
            }

            format!("{color}{text}{}", if color.is_empty() { "" } else { RESET })
        })
        .collect()
}

/// A file's list label with how many held findings are on it, so the file list shows where the feedback is.
pub(super) fn label(label: &str, marks: &[Mark], path: &str) -> String {
    match marks.iter().filter(|mark| mark.file == path).count() {
        0 => label.to_owned(),
        count => format!("{label} \u{25c6}{count}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mark(file: &str, line: i64, severity: Severity, keep: bool, summary: &str) -> Mark {
        Mark { file: file.to_owned(), line, severity, keep, summary: summary.to_owned() }
    }

    fn plain(row: &str) -> String {
        let mut out = String::new();
        let mut chars = row.chars();

        while let Some(next) = chars.next() {
            if next == '\u{1b}' {
                for skipped in chars.by_ref() {
                    if skipped == 'm' {
                        break;
                    }
                }
            } else {
                out.push(next);
            }
        }

        out.trim().to_owned()
    }

    fn held_pair() -> Vec<Mark> {
        vec![
            mark("a.ts", 9, Severity::Future, false, "idea"),
            mark("a.ts", 4, Severity::ChangeRequested, true, "bad"),
        ]
    }

    #[test]
    fn rows_list_a_files_findings_by_line_kept_filled_and_dropped_hollow() {
        let drawn: Vec<String> = rows(&held_pair(), "a.ts", 60).iter().map(|row| plain(row)).collect();

        assert_eq!(drawn, ["\u{25c6} L4 change: bad", "\u{25c7} L9 later: idea"]);
        assert!(rows(&held_pair(), "b.ts", 60).is_empty());
    }

    #[test]
    fn a_kept_change_request_is_red_and_a_dropped_one_is_dim() {
        let marks = [
            mark("a.ts", 1, Severity::ChangeRequested, true, "x"),
            mark("a.ts", 2, Severity::Nit, true, "y"),
        ];
        let drawn = rows(&marks, "a.ts", 20);

        assert!(drawn[0].starts_with(RED) && drawn[0].ends_with(RESET));
        assert!(drawn[1].starts_with(YELLOW) && drawn[1].ends_with(RESET));
    }

    #[test]
    fn the_file_label_counts_its_findings() {
        assert_eq!(label("a.ts", &held_pair(), "a.ts"), "a.ts \u{25c6}2");
        assert_eq!(label("b.ts", &held_pair(), "b.ts"), "b.ts");
    }
}
