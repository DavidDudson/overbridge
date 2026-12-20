//! The findings view: per review source, reviewer or category, what was found, acted on and noise, and how the sources overlap (`src/perf-findings.ts`).

use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, dim, fit};
use serde::Deserialize;

use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, selectable_rows};
use crate::text::{head, pad_end, pad_start};

const NAME: usize = 30;

const LEGEND: &str = "j/k move   g/G ends   </> column   ⏎ source/reviewer/category   v view   s order   S asc/desc   r reload   q quit   w window";

/// What a row is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindingsMode {
    Source,
    Reviewer,
    Category,
}

impl FindingsMode {
    const fn word(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Reviewer => "reviewer",
            Self::Category => "category",
        }
    }
}

/// One source, reviewer or category with its counts.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FindingRow {
    pub key: String,
    pub findings: i64,
    pub actioned: i64,
    #[serde(rename = "notActioned")]
    pub not_actioned: i64,
    pub pending: i64,
    /// Reason and count, in the order the store lists them.
    #[serde(rename = "byReason")]
    pub by_reason: Vec<(String, i64)>,
    pub overlapping: i64,
    pub unique: i64,
    pub ignored: i64,
    pub noise: i64,
    pub decided: i64,
    #[serde(rename = "uniqueActioned")]
    pub unique_actioned: i64,
}

/// `cells[a][b]`: findings of source `a` that source `b` also raised (the diagonal is `a`'s findings).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FindingsMatrix {
    pub sources: Vec<String>,
    pub cells: Vec<Vec<i64>>,
}

/// The totals the footer and overlap rows read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindingsTotals<'a> {
    pub total: i64,
    pub cross_source: i64,
    pub matrix: &'a FindingsMatrix,
}

/// Share as a whole percent, or `None` with nothing to divide.
fn percent(part: i64, whole: i64) -> Option<i64> {
    (whole > 0).then(|| {
        part.saturating_mul(200)
            .saturating_add(whole)
            .div_euclid(whole.saturating_mul(2))
    })
}

fn noise_rate(row: &FindingRow) -> Option<i64> {
    percent(row.noise, row.decided)
}

fn actioned_rate(row: &FindingRow) -> Option<i64> {
    percent(row.actioned, row.decided)
}

fn overlap_rate(row: &FindingRow) -> Option<i64> {
    percent(row.overlapping, row.findings)
}

fn unique_rate(row: &FindingRow) -> Option<i64> {
    percent(row.unique, row.findings)
}

fn top_reasons(row: &FindingRow, count: usize) -> String {
    let mut reasons: Vec<&(String, i64)> = row.by_reason.iter().collect();

    reasons.sort_by_key(|(_, number)| std::cmp::Reverse(*number));

    reasons
        .into_iter()
        .take(count)
        .map(|(reason, number)| format!("{reason} {number}"))
        .collect::<Vec<_>>()
        .join(", ")
}

const fn count(value: i64) -> Cell {
    Cell::Number(value)
}

fn rate(value: Option<i64>) -> Option<Cell> {
    value.map(Cell::Number)
}

/// The findings view's columns: what the header cells are and how each sorts.
pub const FINDING_COLUMNS: [Column<FindingRow>; 8] = [
    Column {
        id: "key",
        label: "name",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.key.clone())),
    },
    Column {
        id: "found",
        label: "found",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.findings)),
    },
    Column {
        id: "actioned",
        label: "actioned",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| rate(actioned_rate(row)),
    },
    Column {
        id: "noise",
        label: "noise",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| rate(noise_rate(row)),
    },
    Column {
        id: "open",
        label: "open",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.pending)),
    },
    Column {
        id: "overlap",
        label: "overlap",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| rate(overlap_rate(row)),
    },
    Column {
        id: "unique",
        label: "unique",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| rate(unique_rate(row)),
    },
    Column {
        id: "ignored",
        label: "ignored",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(count(row.ignored)),
    },
];

/// The columns `s` steps through, in order.
pub const FINDING_PRESETS: [&str; 5] = ["noise", "found", "overlap", "actioned", "ignored"];

/// The sort the view starts in: noisiest first.
pub const FINDING_DEFAULT: SortState = SortState {
    column: "noise",
    desc: true,
};

/// The rows ordered by `sort` (the default when there is none); equal rows keep the order they come in.
#[must_use]
pub fn list_findings(rows: &[FindingRow], sort: Option<SortState>) -> Vec<FindingRow> {
    sort_rows(rows, &FINDING_COLUMNS, sort.or(Some(FINDING_DEFAULT)))
}

fn shown(value: Option<i64>) -> String {
    value.map_or_else(|| "-".to_owned(), |share| format!("{share}%"))
}

fn line(row: &FindingRow, inner: usize) -> String {
    let text = [
        pad_end(&head(&row.key, NAME), NAME),
        pad_start(&row.findings.to_string(), 5),
        pad_start(&shown(actioned_rate(row)), 8),
        pad_start(&shown(noise_rate(row)), 5),
        pad_start(&row.pending.to_string(), 5),
        pad_start(&shown(overlap_rate(row)), 7),
        pad_start(&shown(unique_rate(row)), 6),
        pad_start(&row.ignored.to_string(), 7),
        top_reasons(row, 2),
    ]
    .join(" ");

    head(&text, inner)
}

fn header_line(sort: Option<SortState>) -> String {
    let cell = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);

    [
        cell("name", pad_end("name", NAME), "key"),
        cell("found", pad_start("found", 5), "found"),
        cell("actioned", pad_start("actioned", 8), "actioned"),
        cell("noise", pad_start("noise", 5), "noise"),
        cell("open", pad_start("open", 5), "open"),
        cell("overlap", pad_start("overlap", 7), "overlap"),
        cell("unique", pad_start("unique", 6), "unique"),
        cell("ignored", pad_start("ignored", 7), "ignored"),
        "top reasons".to_owned(),
    ]
    .join(" ")
}

fn matrix_line(matrix: &FindingsMatrix) -> String {
    if matrix.sources.len() < 2 {
        return "overlap: only one source has findings".to_owned();
    }

    let cell = |row: usize, column: usize| {
        matrix
            .cells
            .get(row)
            .and_then(|cells| cells.get(column))
            .copied()
            .unwrap_or(0)
    };
    let parts: Vec<String> = matrix
        .sources
        .iter()
        .enumerate()
        .map(|(row, source)| {
            let others: Vec<String> = matrix
                .sources
                .iter()
                .enumerate()
                .filter(|(column, _)| *column != row)
                .map(|(column, other)| {
                    let share = percent(cell(row, column), cell(row, row))
                        .map_or_else(|| "undefined".to_owned(), |value| value.to_string());

                    format!("{other} {share}%")
                })
                .collect();

            format!("{source}: {}", others.join(", "))
        })
        .collect();

    format!("overlap {}", parts.join(" | "))
}

fn selected_line(row: Option<&FindingRow>) -> String {
    row.map_or_else(String::new, |row| {
        let reasons = top_reasons(row, 6);

        format!(
            "{}: {} actioned, {} not actioned ({}), {} actioned that no one else raised",
            row.key,
            row.actioned,
            row.not_actioned,
            if reasons.is_empty() {
                "no reasons"
            } else {
                &reasons
            },
            row.unique_actioned
        )
    })
}

/// The findings view as screen rows: the selected row's reasons, then the overlap of the sources.
#[must_use]
pub fn render_findings(
    totals: &FindingsTotals<'_>,
    mode: FindingsMode,
    list: &[FindingRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame
        .height
        .saturating_sub(VIEW_CHROME)
        .saturating_sub(2)
        .max(1);
    let titled = sort_title(frame.sort, &FINDING_COLUMNS);
    let order = if titled.is_empty() {
        "default order"
    } else {
        &titled
    };
    let lines: Vec<String> = list
        .iter()
        .skip(cursor.offset)
        .take(body)
        .map(|row| line(row, inner))
        .collect();
    let mut rows = vec![
        box_top(
            &format!(
                "Review findings by {} · {} · {order}",
                mode.word(),
                frame.window_label
            ),
            frame.width,
        ),
        box_row(&dim(&fit(&header_line(frame.sort), inner))),
    ];

    rows.extend(selectable_rows(&lines, cursor, inner));
    rows.extend(filler_rows(
        lines.len(),
        body,
        inner,
        list.is_empty()
            .then_some("no findings recorded in this window"),
    ));
    rows.push(box_row(&fit(
        &selected_line(list.get(cursor.selected)),
        inner,
    )));
    rows.push(box_row(&fit(&matrix_line(totals.matrix), inner)));
    rows.push(footer_row(frame.message, LEGEND, inner));
    rows.push(box_bottom(
        frame.width,
        &format!(
            "{} findings, {} raised by several sources",
            totals.total, totals.cross_source
        ),
        Color::Yellow,
    ));

    rows
}
