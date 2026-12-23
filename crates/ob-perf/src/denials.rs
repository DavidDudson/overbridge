//! The tool denials view: one row per case; the selected row's reason, tools and workspaces show below (`src/perf-views.ts`).

use ob_table::{Cell, Column, Kind, SortState, locale_cmp, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, dim, fit, plural};
use serde::Deserialize;

use crate::frame::{
    ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, percent, selectable_rows,
};
use crate::text::{ago, head, pad_end, pad_start};

/// One refusal case of `denials` in `perf.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct DenialRow {
    pub source: String,
    pub rule: String,
    /// The newest record's reason.
    pub reason: String,
    pub count: i64,
    pub workspaces: Vec<String>,
    pub tools: Vec<String>,
    #[serde(rename = "commandClasses")]
    pub command_classes: Vec<String>,
    #[serde(rename = "firstAt", deserialize_with = "crate::whole::whole")]
    pub first_at: i64,
    #[serde(rename = "lastAt", deserialize_with = "crate::whole::whole")]
    pub last_at: i64,
}

/// The denials view's columns: what the header cells are and how each sorts.
pub const DENIAL_COLUMNS: [Column<DenialRow>; 5] = [
    Column {
        id: "from",
        label: "from",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.source.clone())),
    },
    Column {
        id: "rule",
        label: "rule",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.rule.clone())),
    },
    Column {
        id: "count",
        label: "count",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.count)),
    },
    Column {
        id: "ws",
        label: "ws",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| {
            Some(Cell::Number(
                i64::try_from(row.workspaces.len()).unwrap_or(i64::MAX),
            ))
        },
    },
    Column {
        id: "last",
        label: "last seen",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.last_at)),
    },
];

/// The columns `s` steps through, in order.
pub const DENIAL_PRESETS: [&str; 3] = ["count", "last", "ws"];

/// The sort the view starts in: most refused first.
pub const DENIAL_DEFAULT: SortState = SortState {
    column: "count",
    desc: true,
};

/// The rows ordered by `sort` (the default when there is none); equal rows keep the default order: most refused, newest, rule.
#[must_use]
pub fn list_denials(rows: &[DenialRow], sort: Option<SortState>) -> Vec<DenialRow> {
    let mut base = rows.to_vec();

    base.sort_by(|first, second| {
        second
            .count
            .cmp(&first.count)
            .then(second.last_at.cmp(&first.last_at))
            .then_with(|| locale_cmp(&first.rule, &second.rule))
    });

    sort_rows(&base, &DENIAL_COLUMNS, sort.or(Some(DENIAL_DEFAULT)))
}

/// One line per case: source, rule, count, workspaces hit and when it was last seen.
fn table_line(row: &DenialRow, now: i64) -> String {
    format!(
        "{} {} {}  {}  last {}",
        pad_end(&row.source, 10),
        pad_end(&head(&row.rule, 56), 56),
        pad_start(&format!("{}×", row.count), 6),
        pad_start(&format!("{} ws", row.workspaces.len()), 6),
        ago(now.saturating_sub(row.last_at)),
    )
}

fn detail(row: Option<&DenialRow>, total: i64, now: i64) -> [String; 3] {
    let Some(row) = row else {
        return [String::new(), String::new(), String::new()];
    };
    let classes = if row.command_classes.is_empty() {
        String::new()
    } else {
        format!(" ({})", row.command_classes.join(", "))
    };

    [
        format!("why     {}", row.reason),
        format!(
            "what    {}{classes}, {}% of the listed denials, first seen {} ago",
            row.tools.join(", "),
            percent(row.count, total),
            ago(now.saturating_sub(row.first_at)),
        ),
        format!("in      {}", row.workspaces.join(", ")),
    ]
}

/// The tool denials view as screen rows. `now` is epoch ms.
#[must_use]
pub fn render_denials(
    list: &[DenialRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    now: i64,
) -> Vec<String> {
    let sort = frame.sort;
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let mark = |label: &str, padded: String, id: &str, last: bool| {
        mark_cell(&padded, label, sort, id, last)
    };
    let header = format!(
        "{} {} {}  {}  {}",
        mark("from", pad_end("from", 10), "from", false),
        mark("rule", pad_end("rule", 56), "rule", false),
        mark("count", pad_start("count", 6), "count", false),
        mark("ws", pad_start("ws", 6), "ws", false),
        mark_cell("last seen", "last seen", sort, "last", true),
    );
    let visible: Vec<DenialRow> = list
        .iter()
        .skip(cursor.offset)
        .take(body)
        .cloned()
        .collect();
    let lines: Vec<String> = visible.iter().map(|row| table_line(row, now)).collect();
    let total: i64 = list.iter().map(|row| row.count).sum();
    let empty_note = list.is_empty().then_some("no denials: the guard, the permission classifier and your rejections are recorded as they happen");
    let title = sort_title(sort, &DENIAL_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let legend = "j/k move   g/G ends   </> column   v view   s order   S asc/desc   r reload   q quit   w window";
    let mut rows = vec![
        box_top(
            &format!("Tool denials · {} · {title}", frame.window_label),
            frame.width,
        ),
        box_row(&dim(&fit(&header, inner))),
    ];

    rows.extend(selectable_rows(&lines, cursor, inner));
    rows.extend(filler_rows(visible.len(), body, inner, empty_note));
    rows.extend(
        detail(list.get(cursor.selected), total, now)
            .iter()
            .map(|line| box_row(&fit(line, inner))),
    );
    rows.push(footer_row(frame.message, legend, inner));
    rows.push(box_bottom(
        frame.width,
        &format!(
            "{}, {}",
            plural(list.len(), "case"),
            plural(usize::try_from(total).unwrap_or(0), "denial")
        ),
        Color::Yellow,
    ));

    rows
}
