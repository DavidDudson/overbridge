//! Where a long row breaks. The state counts its visual lines with the same breaks and texts the renderer draws.

use ob_action::{FindingSeverity, HeldMark};
use ob_proto::gui::{FileNote, Risk};
use unicode_width::UnicodeWidthChar as _;

use crate::focus::{reasons, safe_to_skip};

pub const TAB_COLUMNS: usize = 4;

/// Columns of text each kind of row holds before it wraps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Columns {
    /// A unified line, after its sign.
    pub line: usize,
    /// One side of a split line, after its sign.
    pub half: usize,
    /// A word-diff code row, after both numbers and its sign.
    pub words: usize,
    /// A finding, risk, reason or thread row.
    pub note: usize,
}

/// Byte offsets at which `text` starts a new visual line. A tab is never split.
pub fn line_breaks(text: &str, columns: usize) -> impl Iterator<Item = usize> {
    text.char_indices()
        .scan(0_usize, move |used, (at, found)| {
            let wide = if found == '\t' {
                TAB_COLUMNS
            } else {
                found.width().unwrap_or(0)
            };
            let breaks = *used > 0 && used.saturating_add(wide) > columns;
            *used = if breaks {
                wide
            } else {
                used.saturating_add(wide)
            };
            Some(breaks.then_some(at))
        })
        .flatten()
}

#[must_use]
pub fn line_count(text: &str, columns: usize) -> usize {
    line_breaks(text, columns).count().saturating_add(1)
}

/// A finding after its glyph: `place` says where it is when no file header above does.
#[must_use]
pub fn finding_text(held: &HeldMark, place: &str) -> String {
    let tier = match held.severity {
        FindingSeverity::ChangeRequested => "change",
        FindingSeverity::Nit => "nit",
        FindingSeverity::Future | FindingSeverity::Unknown => "later",
    };
    let stale = if held.stale {
        " (the checkout moved since the review)"
    } else {
        ""
    };
    format!("{place}L{} {tier}: {}{stale}", held.line, held.summary)
}

#[must_use]
pub fn risk_text(risk: &Risk) -> String {
    let lines = match risk.lines {
        Some((from, to)) if from == to => format!("L{from} "),
        Some((from, to)) => format!("L{from}\u{2013}{to} "),
        None => String::new(),
    };
    format!("\u{25b2} {lines}risk: {}", risk.why)
}

/// Why a hidden file is safe to skip.
#[must_use]
pub fn why_text(note: &FileNote) -> String {
    let text: Vec<&str> = reasons(note)
        .into_iter()
        .copied()
        .filter_map(safe_to_skip)
        .collect();
    text.join(" ")
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_line_breaks_at_the_column_without_splitting_a_tab() {
        let cases: [(&str, usize, &[usize]); 6] = [
            ("", 4, &[]),
            ("abcd", 4, &[]),
            ("\u{6f22}\u{5b57}\u{6f22}", 4, &[6]),
            ("abcdefghi", 4, &[4, 8]),
            ("ab\tc", 4, &[2, 3]),
            ("\u{e9}\u{e9}\u{e9}", 2, &[4]),
        ];

        for (text, columns, expected) in cases {
            assert_eq!(
                line_breaks(text, columns).collect::<Vec<_>>(),
                expected,
                "{text:?}"
            );
        }
    }
}
