//! What the list views share: where a view is drawn, the cursor, and the rows around a table (`src/perf-views.ts`).

use ob_table::SortState;
use ob_termtext::{bold, box_row, dim, fit, inverse};

/// Rows of a list view's frame besides its table: top border, header, three detail rows, footer and bottom border.
pub(crate) const VIEW_CHROME: usize = 7;

/// Where a view is drawn: its size, what its title says of the time window, and the sort and message it shows.
#[derive(Debug, Clone)]
pub struct ViewFrame<'a> {
    pub height: usize,
    pub width: usize,
    pub window_label: &'a str,
    pub sort: Option<SortState>,
    pub message: &'a str,
}

/// The selected row of a list view, and the first row shown.
#[derive(Debug, Clone, Copy)]
pub struct ListCursor {
    pub selected: usize,
    pub offset: usize,
}

/// The status row: `message` when there is one, else the key legend.
pub(crate) fn footer_row(message: &str, legend: &str, inner: usize) -> String {
    box_row(&if message.is_empty() {
        dim(&fit(legend, inner))
    } else {
        bold(&fit(message, inner))
    })
}

/// `lines` as rows, the selected one inverted.
pub(crate) fn selectable_rows(lines: &[String], cursor: ListCursor, inner: usize) -> Vec<String> {
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let text = fit(line, inner);

            box_row(&if cursor.offset.saturating_add(index) == cursor.selected {
                inverse(&text)
            } else {
                text
            })
        })
        .collect()
}

/// Blank rows after `shown` up to `body`; the first carries `empty_note` when the list has no rows at all.
pub(crate) fn filler_rows(
    shown: usize,
    body: usize,
    inner: usize,
    empty_note: Option<&str>,
) -> Vec<String> {
    (0..body.saturating_sub(shown))
        .map(|index| {
            box_row(&match empty_note {
                Some(note) if index == 0 => dim(&fit(note, inner)),
                _ => fit("", inner),
            })
        })
        .collect()
}

/// `part` of `whole` as a percentage with one decimal, as JavaScript prints it (`50`, `37.5`).
pub(crate) fn percent(part: i64, whole: i64) -> String {
    if whole <= 0 {
        return "0".to_owned();
    }

    let tenths = (f64::from(i32::try_from(part).unwrap_or(i32::MAX))
        / f64::from(i32::try_from(whole).unwrap_or(i32::MAX))
        * 1000.0)
        .round()
        / 10.0;

    format!("{tenths}")
}
