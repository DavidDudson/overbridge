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
