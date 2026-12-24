//! The diff as lines: side-by-side rows for the overlay, one column for the tab's diff column.

use ob_diff::{SideRow, SideText};

use super::term::{GREEN, RED, RESET, clip_ansi, dim, fit, strip_control, text_width};
use super::words::{Seg, WordPair, paint_segs, word_segments};

/// The width of an inline view that cuts no line and pads none.
pub(crate) const UNCUT: usize = usize::MAX;

fn pad(text: &str, width: usize) -> String {
    if width == UNCUT {
        text.to_owned()
    } else {
        fit(text, width)
    }
}

/// The text in the colour, tabs expanded, fitted to the width in columns.
fn colour_cell(text: &str, width: usize, color: &str) -> String {
    let tail = if color.is_empty() { "" } else { RESET };

    format!("{color}{}{tail}", pad(&text.replace('\t', "  "), width))
}

/// A side's text in the colour when it changed, its tabs drawn as `gap`.
fn gap_cell(side: &SideText, gap: &str, width: usize, color: &str) -> String {
    let color = if side.changed { color } else { "" };

    colour_cell(&side.text.replace('\t', gap), width, color)
}

fn is_changed(side: Option<&SideText>) -> bool {
    side.is_some_and(|text| text.changed)
}

/// Tabs as two spaces; as an arrow when that would draw two different lines alike.
const fn tab(marked: bool) -> &'static str {
    if marked { "\u{2192} " } else { "  " }
}

/// Whether a removed line and the added line beside it differ only in what a tab is drawn as.
fn alike(left: Option<&SideText>, right: Option<&SideText>) -> bool {
    let (Some(left), Some(right)) = (left, right) else {
        return false;
    };

    left.changed
        && right.changed
        && left.text != right.text
        && left.text.replace('\t', tab(false)) == right.text.replace('\t', tab(false))
}

/// The words a removed line and the added line beside it share and change.
fn words_of(left: Option<&SideText>, right: Option<&SideText>) -> Option<WordPair> {
    let (Some(left), Some(right)) = (left, right) else {
        return None;
    };

    if !left.changed || !right.changed {
        return None;
    }
    let marked = alike(Some(left), Some(right));
    let plain = |text: &str| strip_control(&text.replace('\t', tab(marked)));

    word_segments(&plain(&left.text), &plain(&right.text))
}

/// The segments painted in the colour after the sign, fitted to the width: a cut ends in an ellipsis.
fn seg_cell(sign: &str, segs: &[Seg], width: usize, color: &str) -> String {
    let joined: String = segs.iter().map(|seg| seg.text.as_str()).collect();
    let used = text_width(sign).saturating_add(text_width(&joined));
    let head = if sign.is_empty() {
        String::new()
    } else {
        format!("{color}{sign}{RESET}")
    };
    let body = format!("{head}{}", paint_segs(segs, color));

    if width == UNCUT {
        return body;
    }

    if used <= width {
        return format!("{body}{}", " ".repeat(width.saturating_sub(used)));
    }

    format!(
        "{}{color}…{RESET}",
        clip_ansi(&body, width.saturating_sub(1))
    )
}

/// Side-by-side rows laid out in the width: the old line on the left, red when removed, the new one on the right, green when added.
pub(crate) fn pair_rows(rows: &[SideRow], width: usize) -> Vec<String> {
    let half = (width.saturating_sub(3) / 2).max(1);

    rows.iter()
        .map(|row| {
            let SideRow::Pair { left, right } = row else {
                return match row {
                    SideRow::Note(note) => dim(&pad(note, width)),
                    SideRow::Pair { .. } => String::new(),
                };
            };
            let words = words_of(left.as_ref(), right.as_ref());
            let gap = tab(alike(left.as_ref(), right.as_ref()));
            let cell = |side: Option<&SideText>, color: &str| {
                side.map_or_else(|| " ".repeat(half), |text| gap_cell(text, gap, half, color))
            };
            let (old, new) = words.map_or_else(
                || (cell(left.as_ref(), RED), cell(right.as_ref(), GREEN)),
                |pair| {
                    (
                        seg_cell("", &pair.old, half, RED),
                        seg_cell("", &pair.new, half, GREEN),
                    )
                },
            );

            format!("{old}{}{new}", dim(" │ "))
        })
        .collect()
}

fn is_change(row: &SideRow) -> bool {
    matches!(row, SideRow::Pair { left, right } if is_changed(left.as_ref()) || is_changed(right.as_ref()))
}

/// One run of changed rows: its removed lines in red, then its added lines in green.
fn run_lines(run: &[(Option<&SideText>, Option<&SideText>)], width: usize) -> Vec<String> {
    let words: Vec<Option<WordPair>> = run
        .iter()
        .map(|(left, right)| words_of(*left, *right))
        .collect();
    let line = |sign: &str, text: &SideText, color: &str, gap: &str| {
        colour_cell(
            &format!("{sign}{}", text.text.replace('\t', gap)),
            width,
            if text.changed { color } else { "" },
        )
    };
    let removed = run.iter().zip(&words).filter_map(|((left, right), pair)| {
        left.map(|text| {
            pair.as_ref().map_or_else(
                || line("-", text, RED, tab(alike(*left, *right))),
                |found| seg_cell("-", &found.old, width, RED),
            )
        })
    });
    let added = run.iter().zip(&words).filter_map(|((left, right), pair)| {
        right.map(|text| {
            pair.as_ref().map_or_else(
                || line("+", text, GREEN, tab(alike(*left, *right))),
                |found| seg_cell("+", &found.new, width, GREEN),
            )
        })
    });

    removed.chain(added).collect()
}

/// The same rows as `pair_rows`, one column wide: context once, and each run of changes as its removed lines in red, then its
/// added lines in green, so a narrow pane never splits the diff in two.
pub(crate) fn inline_rows(rows: &[SideRow], width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0_usize;

    while let Some(row) = rows.get(at) {
        at = at.saturating_add(1);

        match row {
            SideRow::Note(note) => out.push(dim(&pad(note, width))),
            SideRow::Pair { left, right } if !is_change(row) => {
                let text = right
                    .as_ref()
                    .or(left.as_ref())
                    .map_or("", |side| side.text.as_str());

                out.push(colour_cell(&format!(" {text}"), width, ""));
            }
            SideRow::Pair { .. } => {
                let run: Vec<(Option<&SideText>, Option<&SideText>)> = rows
                    .iter()
                    .skip(at.saturating_sub(1))
                    .take_while(|next| is_change(next))
                    .filter_map(|next| match next {
                        SideRow::Pair { left, right } => Some((left.as_ref(), right.as_ref())),
                        SideRow::Note(_) => None,
                    })
                    .collect();

                at = at.saturating_sub(1).saturating_add(run.len());
                out.extend(run_lines(&run, width));
            }
        }
    }

    out
}
