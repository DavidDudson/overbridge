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
        Mark {
            file: file.to_owned(),
            line,
            severity,
            keep,
            summary: summary.to_owned(),
        }
    }

    fn strip_ansi_and_trim(row: &str) -> String {
        let mut out = String::new();
        let mut chars = row.chars();

        while let Some(next) = chars.next() {
            if next == '\u{1b}' {
                chars.by_ref().find(|skipped| *skipped == 'm');
            } else {
                out.push(next);
            }
        }

        out.trim().to_owned()
    }

    fn unsorted_kept_and_dropped_marks() -> Vec<Mark> {
        vec![
            mark("a.ts", 9, Severity::Future, false, "idea"),
            mark("a.ts", 4, Severity::ChangeRequested, true, "bad"),
        ]
    }

    #[test]
    fn rows_list_a_files_findings_by_line_kept_filled_and_dropped_hollow() {
        let drawn: Vec<String> = rows(&unsorted_kept_and_dropped_marks(), "a.ts", 60)
            .iter()
            .map(|row| strip_ansi_and_trim(row))
            .collect();

        assert_eq!(
            drawn,
            ["\u{25c6} L4 change: bad", "\u{25c7} L9 later: idea"]
        );
        assert_eq!(
            rows(&unsorted_kept_and_dropped_marks(), "b.ts", 60),
            Vec::<String>::new()
        );
    }

    #[test]
    fn kept_rows_take_their_severity_colour_and_dropped_rows_are_dim() {
        let marks = [
            mark("a.ts", 1, Severity::ChangeRequested, true, "x"),
            mark("a.ts", 2, Severity::Nit, true, "y"),
            mark("a.ts", 3, Severity::Future, true, "z"),
            mark("a.ts", 4, Severity::ChangeRequested, false, "w"),
        ];
        let drawn = rows(&marks, "a.ts", 20);

        assert!(drawn[0].starts_with(RED) && drawn[0].ends_with(RESET));
        assert!(drawn[1].starts_with(YELLOW) && drawn[1].ends_with(RESET));
        assert!(drawn[2].starts_with('\u{25c6}') && !drawn[2].contains(RESET));
        assert!(!drawn[3].starts_with(RED) && !drawn[3].starts_with(YELLOW));
        assert_eq!(drawn[3], dim(&fit("\u{25c7} L4 change: w", 20)));
    }

    #[test]
    fn a_summary_wider_than_the_row_is_cut_to_the_width() {
        let marks = [mark(
            "a.ts",
            1,
            Severity::Future,
            true,
            "a very long summary indeed",
        )];

        let cut = strip_ansi_and_trim(&rows(&marks, "a.ts", 12)[0]);

        assert!(cut.starts_with("\u{25c6} L1 later"));
        assert!(cut.chars().count() <= 12);
    }

    #[test]
    fn the_file_label_counts_its_findings() {
        assert_eq!(
            label("a.ts", &unsorted_kept_and_dropped_marks(), "a.ts"),
            "a.ts \u{25c6}2"
        );
        assert_eq!(
            label("b.ts", &unsorted_kept_and_dropped_marks(), "b.ts"),
            "b.ts"
        );
    }
}
