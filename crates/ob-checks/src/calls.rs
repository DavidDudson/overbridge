use num_traits::ToPrimitive as _;
use ob_checkq::estimate::format_duration;
use ob_history::calls::Call;
use ob_history::num::to_f64;
use ob_history::views::Tool;
use ob_table::{Cell, Column, Kind, mark_cell, sort_title};
use ob_termtext::{
    Color, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, strip_control,
};

use crate::CHECKS_CHROME;
use crate::queue::{ChecksView, footer};
use crate::recent::RECENT_LEGEND;
use crate::text::{column, token_text};

const AGO_COLUMNS: usize = 10;
const WS_COLUMNS: usize = 24;
const RESULT_COLUMNS: usize = 10;
const TIME_COLUMNS: usize = 7;
const CLASS_COLUMNS: usize = 9;
const CTX_COLUMNS: usize = 7;
const TOOL_COLUMNS: usize = 12;

#[must_use]
pub fn call_key(call: &Call) -> String {
    format!("{}@{}", call.ws, call.id)
}

fn whole_ms(ms: f64) -> u64 {
    ms.max(0.0).to_u64().unwrap_or(0)
}

pub(crate) fn took_ms(call: &Call) -> Option<f64> {
    call.end.map(|end| end - call.start)
}

const fn result_of(call: &Call) -> &'static str {
    match (call.end, call.failed) {
        (None, _) => "▶ running",
        (_, true) => "✗ failed",
        _ => "✓ ok",
    }
}

const fn color_of(call: &Call) -> Color {
    match (call.end, call.failed) {
        (None, _) => Color::Blue,
        (_, true) => Color::Red,
        _ => Color::Green,
    }
}

fn added(call: &Call) -> Option<f64> {
    call.ctx.as_ref().and_then(|ctx| ctx.added)
}

fn text(id: &'static str, value: fn(&Call) -> Option<Cell>) -> Column<Call> {
    Column {
        id,
        label: id,
        kind: Kind::Text,
        starts_asc: false,
        value,
    }
}

fn number(id: &'static str, starts_asc: bool, value: fn(&Call) -> Option<Cell>) -> Column<Call> {
    Column {
        id,
        label: id,
        kind: Kind::Number,
        starts_asc,
        value,
    }
}

#[must_use]
pub fn call_columns(all: bool) -> Vec<Column<Call>> {
    let mut columns: Vec<Column<Call>> = vec![
        number("started", true, |call| Some(Cell::Float(-call.start))),
        text("workspace", |call| Some(Cell::Text(call.ws.clone()))),
    ];

    if all {
        columns.push(text("tool", |call| Some(Cell::Text(call.tool.clone()))));
    }
    columns.extend([
        text("result", |call| {
            Some(Cell::Text(result_of(call).to_owned()))
        }),
        number("took", false, |call| took_ms(call).map(Cell::Float)),
        number("context", false, |call| added(call).map(Cell::Float)),
        text("class", |call| call.cls.clone().map(Cell::Text)),
        text("what", |call| {
            Some(Cell::Text(
                call.label.clone().unwrap_or_else(|| call.tool.clone()),
            ))
        }),
    ]);

    columns
}

pub(crate) fn call_cells(call: &Call, now: i64) -> [String; 8] {
    let context = added(call)
        .and_then(|count| count.to_i64())
        .map_or_else(|| "-".to_owned(), |count| format!("+{}", token_text(count)));

    [
        format!(
            "{} ago",
            format_duration(whole_ms(to_f64(now) - call.start))
        ),
        strip_control(&call.ws),
        strip_control(&call.tool),
        result_of(call).to_owned(),
        took_ms(call).map_or_else(|| "-".to_owned(), |ms| format_duration(whole_ms(ms))),
        context,
        strip_control(call.cls.as_deref().unwrap_or("")),
        strip_control(call.label.as_deref().unwrap_or(&call.tool)),
    ]
}

fn row_text(call: &Call, now: i64, all: bool) -> String {
    let [ago, _, tool, result, elapsed, context, _, what] = call_cells(call, now);
    let mut parts = vec![cell(&ago, AGO_COLUMNS), column(&call.ws, WS_COLUMNS)];

    if all {
        parts.push(column(&tool, TOOL_COLUMNS));
    }
    parts.extend([
        cell(&result, RESULT_COLUMNS),
        cell(&elapsed, TIME_COLUMNS),
        cell(&format!("{context:>CTX_COLUMNS$}"), CTX_COLUMNS),
        cell(call.cls.as_deref().unwrap_or(""), CLASS_COLUMNS),
        what,
    ]);

    parts.join(" ")
}

#[must_use]
pub fn call_totals(rows: &[Call]) -> String {
    let failed = rows.iter().filter(|call| call.failed).count();
    let ms: f64 = rows.iter().filter_map(took_ms).sum();

    format!(
        "{} calls · {failed} failed · took {}",
        rows.len(),
        format_duration(whole_ms(ms))
    )
}

#[must_use]
pub fn render_calls(rows: &[Call], tool: Tool, view: &ChecksView<'_>) -> Vec<String> {
    let inner = view.width.saturating_sub(4);
    let body = view.height.saturating_sub(CHECKS_CHROME).max(1);
    let sort = view.sort;
    let all = tool == Tool::All;
    let noun = match tool {
        Tool::All => "tool",
        Tool::Bash => "Bash",
        Tool::Repl => "REPL",
        Tool::Poll => "Poll",
    };
    let mark =
        |label: &str, width: usize| mark_cell(&cell(label, width), label, sort, label, false);
    let mut head = vec![mark("started", AGO_COLUMNS), mark("workspace", WS_COLUMNS)];

    if all {
        head.push(mark("tool", TOOL_COLUMNS));
    }
    head.extend([
        mark("result", RESULT_COLUMNS),
        mark("took", TIME_COLUMNS),
        mark_cell(
            &format!("{:>CTX_COLUMNS$}", "context"),
            "context",
            sort,
            "context",
            false,
        ),
        mark("class", CLASS_COLUMNS),
        mark_cell("what", "what", sort, "what", true),
    ]);

    let visible: Vec<&Call> = rows.iter().skip(view.offset).take(body).collect();
    let mut lines: Vec<String> = visible
        .iter()
        .enumerate()
        .map(|(at, call)| {
            let text = fit(&row_text(call, view.now, all), inner);

            box_row(&if view.offset.saturating_add(at) == view.selected {
                inverse(&text)
            } else {
                colorize(&text, color_of(call))
            })
        })
        .collect();
    let empty = if view.filter_note.is_empty() {
        format!("no {noun} calls in this window")
    } else {
        format!("no {noun} calls match {}", view.filter_note)
    };

    for at in 0..body.saturating_sub(visible.len()) {
        lines.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(&empty, inner))
        } else {
            fit("", inner)
        }));
    }

    let filtered = if view.filter_note.is_empty() {
        String::new()
    } else {
        format!(
            " · {} · {} of {}",
            view.filter_note,
            rows.len(),
            view.total.unwrap_or(rows.len())
        )
    };
    let marked = sort.map_or_else(String::new, |_| {
        format!(" · {}", sort_title(sort, &call_columns(all)))
    });
    let title = format!(
        "Recent {noun} calls ({}){filtered}{marked}",
        view.window_label.unwrap_or("1h")
    );
    let mut out = vec![
        box_top(&title, view.width),
        box_row(&dim(&fit(&head.join(" "), inner))),
    ];

    out.extend(lines);
    out.push(box_row(&footer(view.message, RECENT_LEGEND, inner)));
    out.push(box_bottom(view.width, &call_totals(rows), Color::Blue));

    out
}
