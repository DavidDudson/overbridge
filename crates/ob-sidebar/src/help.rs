//! The sidebar's hotkey help panel, pure: the lines of the groups for a width, how many rows the panel takes, its scroll and
//! the rows to draw (`src/help-panel.ts`).

use ob_termtext::{bold, box_divider, box_row, fit, text_width};
use serde::Deserialize;

/// What the bottom border shows to say the panel exists.
pub(crate) const HELP_HINT: &str = "? keys";
/// Under this many inner columns, each key takes its own line.
const NARROW_INNER: usize = 40;
/// A panel is at most a third of the pane, but never fewer rows than `MIN_PANEL_ROWS`.
const PANEL_HEIGHT_DIVISOR: usize = 3;
const MIN_PANEL_ROWS: usize = 4;
/// Rows a panel spends on its divider and title before any content.
const PANEL_CHROME: usize = 2;
const GAP: &str = "  ";

/// One listed key and what it does.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HelpEntry {
    pub key: String,
    pub word: String,
}

/// A titled run of keys.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HelpGroup {
    pub title: String,
    pub entries: Vec<HelpEntry>,
}

/// One group's lines: its header, then its keys, one per line when narrow and flowing along a line when wide.
fn group_lines(group: &HelpGroup, inner: usize) -> Vec<String> {
    let narrow = inner < NARROW_INNER;
    let mut lines = vec![bold(&fit(&group.title, inner))];
    let mut line = String::new();

    for entry in &group.entries {
        let text = format!("{} {}", entry.key, entry.word);

        if narrow {
            lines.push(fit(&format!("  {text}"), inner));
        } else if line.is_empty() {
            line = text;
        } else if text_width(&line)
            .saturating_add(text_width(GAP))
            .saturating_add(text_width(&text))
            <= inner
        {
            line.push_str(GAP);
            line.push_str(&text);
        } else {
            lines.push(fit(&line, inner));
            line = text;
        }
    }

    if !line.is_empty() {
        lines.push(fit(&line, inner));
    }

    lines
}

/// The panel's content lines, each at most `inner` columns: a header per group, then its keys.
#[must_use]
pub fn help_lines(groups: &[HelpGroup], inner: usize) -> Vec<String> {
    groups
        .iter()
        .filter(|group| !group.entries.is_empty())
        .flat_map(|group| group_lines(group, inner))
        .collect()
}

/// Rows the whole panel takes in a pane `height` rows tall holding `line_count` content lines; none when it is closed.
#[must_use]
pub fn panel_rows(open: bool, height: usize, line_count: usize) -> usize {
    if !open {
        return 0;
    }

    let cap = MIN_PANEL_ROWS.max(height / PANEL_HEIGHT_DIVISOR);

    line_count.saturating_add(PANEL_CHROME).min(cap)
}

/// `offset` moved by `delta` lines and kept inside the content for a panel of `rows` rows.
#[must_use]
pub fn scroll_help(offset: usize, delta: i64, line_count: usize, rows: usize) -> usize {
    let visible = rows.saturating_sub(PANEL_CHROME);
    let moved = i64::try_from(offset).unwrap_or(0).saturating_add(delta);
    let last = line_count.saturating_sub(visible);

    usize::try_from(moved.max(0)).unwrap_or(0).min(last)
}

/// The panel's rows (`rows` of them): a divider, a title that says how to scroll and close, then the content from `offset`.
#[must_use]
pub fn render_help(lines: &[String], offset: usize, rows: usize, width: usize) -> Vec<String> {
    if rows == 0 {
        return Vec::new();
    }

    let inner = width.saturating_sub(4);
    let visible = rows.saturating_sub(PANEL_CHROME);
    let at = scroll_help(offset, 0, lines.len(), rows);
    let more = if lines.len() > visible {
        " · j/k scroll"
    } else {
        ""
    };
    let body: Vec<String> = lines
        .iter()
        .skip(at)
        .take(visible)
        .map(|line| box_row(&fit(line, inner)))
        .collect();
    let pad = visible.saturating_sub(body.len());
    let blank = box_row(&" ".repeat(inner));

    std::iter::once(box_divider(width))
        .chain(std::iter::once(box_row(&bold(&fit(
            &format!("Hotkeys{more} · ? close"),
            inner,
        )))))
        .chain(body)
        .chain(std::iter::repeat_n(blank, pad))
        .take(rows)
        .collect()
}

/// The bottom border's label: the hint, then the version when there is one.
#[must_use]
pub fn border_label(version: &str) -> String {
    if version.is_empty() {
        HELP_HINT.to_owned()
    } else {
        format!("{HELP_HINT} · {version}")
    }
}
