//! The errors view: internal errors the engine caught or crashed on, one row per fingerprint (`src/perf-errors.ts`).

use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, dim, fit, inverse, plural};
use serde::Deserialize;

use crate::text::{ago, head, pad_end, pad_start};

/// Rows of the frame around the list: borders, header, detail lines and the footer.
const CHROME: usize = 8;

/// The operation an error failed in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct ErrorOp {
    pub cmd: Option<String>,
    pub argv: Option<String>,
    pub exit: Option<i64>,
    pub timeout: Option<bool>,
}

/// One row of `errors` in `perf.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ErrorRow {
    pub component: String,
    pub message: String,
    pub count: i64,
    #[serde(rename = "firstAt", deserialize_with = "crate::whole::whole")]
    pub first_at: i64,
    #[serde(rename = "lastAt", deserialize_with = "crate::whole::whole")]
    pub last_at: i64,
    pub workspaces: Vec<String>,
    pub stack: Option<String>,
    pub frame: Option<String>,
    pub build: Option<String>,
    #[serde(default)]
    pub fatal: bool,
    pub op: Option<ErrorOp>,
}

/// The sortable columns, in the order of the table.
pub const ERROR_COLUMNS: [Column<ErrorRow>; 6] = [
    Column {
        id: "component",
        label: "component",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.component.clone())),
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
    Column {
        id: "first",
        label: "first seen",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.first_at)),
    },
    Column {
        id: "message",
        label: "message",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.message.clone())),
    },
];

/// The columns `s` steps through, in order.
pub const ERROR_PRESETS: [&str; 4] = ["count", "last", "first", "component"];

/// The sort the view starts in: most frequent first.
pub const ERROR_DEFAULT: SortState = SortState {
    column: "count",
    desc: true,
};

/// The rows ordered by `sort`, or by the default sort when there is none; equal rows keep the fold's order.
#[must_use]
pub fn list_errors(rows: &[ErrorRow], sort: Option<SortState>) -> Vec<ErrorRow> {
    sort_rows(rows, &ERROR_COLUMNS, sort.or(Some(ERROR_DEFAULT)))
}

/// Where and how the errors view is drawn.
#[derive(Debug, Clone)]
pub struct ErrorsScreen<'a> {
    pub selected: usize,
    pub offset: usize,
    pub height: usize,
    pub width: usize,
    pub window_label: &'a str,
    pub sort: Option<SortState>,
    pub message: &'a str,
    /// Epoch ms the ages are counted from.
    pub now: i64,
}

fn header_line(sort: Option<SortState>) -> String {
    let mark = |label: &str, padded: String, id: &str, right: bool| {
        mark_cell(&padded, label, sort, id, right)
    };

    format!(
        "{} {} {}  {}  {}",
        mark("component", pad_end("component", 16), "component", false),
        mark("count", pad_start("count", 7), "count", true),
        mark("ws", pad_start("ws", 6), "ws", true),
        mark("last seen", pad_end("last seen", 8), "last", false),
        mark("message", "message".to_owned(), "message", false),
    )
}

/// A table row: component, count, workspaces, last seen and message.
fn error_line(row: &ErrorRow, now: i64) -> String {
    format!(
        "{} {} {}  last {}  {}",
        pad_end(&head(&row.component, 16), 16),
        pad_start(&format!("{}x", row.count), 7),
        pad_start(&format!("{} ws", row.workspaces.len()), 6),
        pad_start(&ago(now.saturating_sub(row.last_at)), 3),
        head(&row.message, 80),
    )
}

fn list_rows(
    list: &[ErrorRow],
    screen: &ErrorsScreen<'_>,
    body: usize,
    inner: usize,
) -> Vec<String> {
    let mut rows: Vec<String> = list
        .iter()
        .enumerate()
        .skip(screen.offset)
        .take(body)
        .map(|(index, row)| {
            let text = fit(&error_line(row, screen.now), inner);

            box_row(&if index == screen.selected {
                inverse(&text)
            } else {
                text
            })
        })
        .collect();
    let shown = rows.len();

    for index in shown..body {
        rows.push(box_row(&if list.is_empty() && index == 0 {
            dim(&fit(
                "no internal errors recorded. The engine reports what it catches and what crashes",
                inner,
            ))
        } else {
            fit("", inner)
        }));
    }

    rows
}

fn failed_op(op: Option<&ErrorOp>) -> String {
    let Some(op) = op.filter(|op| op.cmd.as_deref().is_some_and(|cmd| !cmd.is_empty())) else {
        return String::new();
    };
    let what = op.argv.as_deref().or(op.cmd.as_deref()).unwrap_or_default();
    let exit = op
        .exit
        .map_or_else(String::new, |code| format!(" exit {code}"));
    let timeout = if op.timeout == Some(true) {
        " (timeout)"
    } else {
        ""
    };

    format!("; failed op {what}{exit}{timeout}")
}

/// The selected row's three detail lines: when, where and the stack; empty with no selection.
fn detail_lines(row: Option<&ErrorRow>, now: i64) -> [String; 3] {
    let Some(row) = row else {
        return [String::new(), String::new(), String::new()];
    };
    let places = if row.workspaces.is_empty() {
        "no workspace named".to_owned()
    } else {
        row.workspaces.join(", ")
    };
    let stack: Vec<&str> = row
        .stack
        .as_deref()
        .unwrap_or("none recorded")
        .split('\n')
        .skip(1)
        .take(2)
        .map(str::trim)
        .collect();
    let stack = stack.join(" | ");
    let stack = if stack.is_empty() {
        row.frame
            .clone()
            .unwrap_or_else(|| "none recorded".to_owned())
    } else {
        stack
    };

    [
        format!(
            "seen    first {} ago, last {} ago{}; build {}",
            ago(now.saturating_sub(row.first_at)),
            ago(now.saturating_sub(row.last_at)),
            if row.fatal {
                ", took a process down"
            } else {
                ""
            },
            row.build.as_deref().unwrap_or("?"),
        ),
        format!("in      {places}{}", failed_op(row.op.as_ref())),
        format!("stack   {stack}"),
    ]
}

/// The legend under the detail: the keys of the pane, then the ones its words add.
const HINT: &str = "j/k move   g/G ends   </> column   v view   s order   S asc/desc   r reload   q quit   w window; overbridge logs tail for the lines";

/// The view as screen rows; the selected row's workspaces, build and stack show below.
#[must_use]
pub fn render_errors(list: &[ErrorRow], screen: &ErrorsScreen<'_>) -> Vec<String> {
    let inner = screen.width.saturating_sub(4);
    let total: i64 = list.iter().map(|row| row.count).sum();
    let title = sort_title(screen.sort, &ERROR_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let foot = if screen.message.is_empty() {
        dim(&fit(HINT, inner))
    } else {
        bold(&fit(screen.message, inner))
    };
    let mut rows = vec![
        box_top(
            &format!("Internal errors · {} · {title}", screen.window_label),
            screen.width,
        ),
        box_row(&dim(&fit(&header_line(screen.sort), inner))),
    ];

    rows.extend(list_rows(
        list,
        screen,
        screen.height.saturating_sub(CHROME).max(1),
        inner,
    ));
    rows.extend(
        detail_lines(list.get(screen.selected), screen.now)
            .iter()
            .map(|line| box_row(&fit(line, inner))),
    );
    rows.push(box_row(&foot));
    rows.push(box_bottom(
        screen.width,
        &format!(
            "{}, {}",
            plural(list.len(), "cause"),
            plural(usize::try_from(total).unwrap_or(0), "error")
        ),
        Color::Yellow,
    ));

    rows
}
