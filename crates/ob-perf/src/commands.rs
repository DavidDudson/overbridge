//! The commands view: Bash calls and check runs, one row per command (`src/perf-views.ts`).

use ob_history::num::to_f64;
use ob_table::{Cell, Column, Kind, SortState, locale_cmp, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, box_bottom, box_row, box_top, colorize, dim, fit, plural};
use serde::Deserialize;

use crate::fmt::{duration_ms, token_text};
use crate::frame::{
    ListCursor, VIEW_CHROME, ViewFrame, filler_rows, footer_row, percent, selectable_rows,
};
use crate::text::{head, pad_end, pad_start};

/// Where a command ran: Claude's Bash tool or `overbridge check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandSource {
    All,
    Bash,
    Check,
}

impl CommandSource {
    const fn word(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Bash => "bash",
            Self::Check => "check",
        }
    }
}

/// One row of `commands` in `perf.json`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CommandRow {
    /// `bash` or `check`.
    pub source: String,
    /// `bun test` for Bash, the group for a check run.
    pub label: String,
    pub cls: String,
    pub count: i64,
    #[serde(deserialize_with = "crate::whole::whole")]
    pub ms: i64,
    /// Absent on a Bash row whose tally has none, as is `failed`.
    #[serde(rename = "maxMs", default, deserialize_with = "crate::whole::whole")]
    pub max_ms: i64,
    #[serde(default)]
    pub failed: i64,
    /// Check queue wait; always 0 for Bash.
    #[serde(rename = "queuedMs", deserialize_with = "crate::whole::whole")]
    pub queued_ms: i64,
    /// Whole command lines, check runs only.
    pub fulls: Vec<String>,
    /// Context the runs added, summed over the `ctx_n` runs whose turn was read.
    pub ctx: i64,
    #[serde(rename = "ctxN")]
    pub ctx_n: i64,
}

/// A row's mean run time in millionths of a millisecond, so equal means compare equal.
fn mean_cell(row: &CommandRow) -> i64 {
    row.ms
        .saturating_mul(1_000_000)
        .checked_div(row.count)
        .unwrap_or(0)
}

/// Mean context a run added; none when no run was measured.
pub(crate) fn mean_ctx(row: &CommandRow) -> Option<i64> {
    // `Math.round`: a half rounds up, for a negative total too
    (row.ctx_n > 0).then(|| {
        row.ctx
            .saturating_mul(2)
            .saturating_add(row.ctx_n)
            .div_euclid(row.ctx_n.saturating_mul(2))
    })
}

fn ctx_cell(row: &CommandRow) -> String {
    if row.ctx_n == 0 {
        "-".to_owned()
    } else {
        format!("+{}", token_text(mean_ctx(row)))
    }
}

/// The commands view's columns: what the header cells are and how each sorts.
pub const COMMAND_COLUMNS: [Column<CommandRow>; 9] = [
    Column {
        id: "command",
        label: "command",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.label.clone())),
    },
    Column {
        id: "from",
        label: "from",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.source.clone())),
    },
    Column {
        id: "kind",
        label: "kind",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.cls.clone())),
    },
    Column {
        id: "runs",
        label: "runs",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.count)),
    },
    Column {
        id: "total",
        label: "total",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.ms)),
    },
    Column {
        id: "mean",
        label: "mean",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(mean_cell(row))),
    },
    Column {
        id: "worst",
        label: "worst",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.max_ms)),
    },
    Column {
        id: "context",
        label: "context",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| mean_ctx(row).map(Cell::Number),
    },
    Column {
        id: "fail",
        label: "fail",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.failed)),
    },
];

/// The columns `s` steps through, in order.
pub const COMMAND_PRESETS: [&str; 5] = ["total", "runs", "worst", "mean", "context"];

/// The sort the view starts in: the slowest single run first.
pub const COMMAND_DEFAULT: SortState = SortState {
    column: "worst",
    desc: true,
};

/// The rows to list: only `source`, ordered by `sort` (the default when there is none). Equal rows keep the base order: most total time, then label.
#[must_use]
pub fn list_commands(
    rows: &[CommandRow],
    source: CommandSource,
    sort: Option<SortState>,
) -> Vec<CommandRow> {
    let mut base: Vec<CommandRow> = rows
        .iter()
        .filter(|row| source == CommandSource::All || row.source == source.word())
        .cloned()
        .collect();

    base.sort_by(|first, second| {
        second
            .ms
            .cmp(&first.ms)
            .then_with(|| locale_cmp(&first.label, &second.label))
    });

    sort_rows(&base, &COMMAND_COLUMNS, sort.or(Some(COMMAND_DEFAULT)))
}

/// What a filter on the list says of itself: its note for the title and how many rows there were before it.
#[derive(Debug, Clone, Default)]
pub struct FilterNote<'a> {
    pub note: &'a str,
    pub total: usize,
}

fn command_line(row: &CommandRow) -> String {
    let mean = to_f64(row.ms) / to_f64(row.count.max(1));

    format!(
        "{} {} {} {} {} {} {} {} {}",
        pad_end(&head(&row.label, 28), 28),
        pad_end(&row.source, 5),
        pad_end(&row.cls, 9),
        pad_start(&row.count.to_string(), 5),
        pad_start(&duration_ms(row.ms), 8),
        pad_start(
            &crate::fmt::duration(if row.count == 0 { 0.0 } else { mean }),
            8
        ),
        pad_start(&duration_ms(row.max_ms), 8),
        pad_start(&ctx_cell(row), 8),
        pad_start(&row.failed.to_string(), 4),
    )
}

/// The full command a row stands for: only a check run keeps it; Bash history stores the leading words.
fn command_full(row: &CommandRow) -> String {
    if !row.fulls.is_empty() {
        return format!("full    {}", row.fulls.join("   "));
    }

    if row.source == "bash" {
        "full    not kept: Bash history stores only the leading words".to_owned()
    } else {
        String::new()
    }
}

fn command_detail(row: Option<&CommandRow>, total: i64) -> [String; 3] {
    let Some(row) = row else {
        return [String::new(), String::new(), String::new()];
    };
    let what = if row.source == "bash" {
        "Claude Bash call"
    } else {
        "overbridge check run"
    };
    let queued = if row.queued_ms > 0 {
        format!(", queued {}", duration_ms(row.queued_ms))
    } else {
        String::new()
    };

    [
        format!(
            "what    {what}, kind {}, {}% of the listed time{queued}",
            row.cls,
            percent(row.ms, total)
        ),
        command_full(row),
        if row.failed > 0 {
            colorize(
                &format!("failed  {} of {} runs", row.failed, row.count),
                Color::Red,
            )
        } else {
            String::new()
        },
    ]
}

const LEGEND: &str = "j/k move   g/G ends   </> column   / filter   v view   f from   s order   S asc/desc   r reload   q quit   t threshold   w window";

/// The commands view as screen rows; the selected row's whole command (check runs only) and queue wait show below.
#[must_use]
pub fn render_commands(
    list: &[CommandRow],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    source: CommandSource,
    filter: &FilterNote<'_>,
) -> Vec<String> {
    let sort = frame.sort;
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(VIEW_CHROME).max(1);
    let mark = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);
    let header = [
        mark("command", pad_end("command", 28), "command"),
        mark("from", pad_end("from", 5), "from"),
        mark("kind", pad_end("kind", 9), "kind"),
        mark("runs", pad_start("runs", 5), "runs"),
        mark("total", pad_start("total", 8), "total"),
        mark("mean", pad_start("mean", 8), "mean"),
        mark("worst", pad_start("worst", 8), "worst"),
        mark("context", pad_start("context", 8), "context"),
        mark("fail", pad_start("fail", 4), "fail"),
    ]
    .join(" ");
    let visible: Vec<&CommandRow> = list.iter().skip(cursor.offset).take(body).collect();
    let lines: Vec<String> = visible.iter().map(|row| command_line(row)).collect();
    let total: i64 = list.iter().map(|row| row.ms).sum();
    let empty_note = list.is_empty().then(|| {
        if filter.note.is_empty() {
            "no commands yet: they fill as Claude runs Bash and `overbridge check` runs".to_owned()
        } else {
            format!("no commands match {}", filter.note)
        }
    });
    let filtered = if filter.note.is_empty() {
        String::new()
    } else {
        format!(" · {} · {} of {}", filter.note, list.len(), filter.total)
    };
    let title = sort_title(sort, &COMMAND_COLUMNS);
    let title = if title.is_empty() {
        "default order"
    } else {
        &title
    };
    let mut rows = vec![
        box_top(
            &format!(
                "Commands · {} · {} · {title}{filtered}",
                frame.window_label,
                source.word()
            ),
            frame.width,
        ),
        box_row(&dim(&fit(&header, inner))),
    ];

    rows.extend(selectable_rows(&lines, cursor, inner));
    rows.extend(filler_rows(
        visible.len(),
        body,
        inner,
        empty_note.as_deref(),
    ));
    rows.extend(
        command_detail(list.get(cursor.selected), total)
            .iter()
            .map(|line| box_row(&fit(line, inner))),
    );
    rows.push(footer_row(frame.message, LEGEND, inner));
    rows.push(box_bottom(
        frame.width,
        &plural(list.len(), "command"),
        Color::Yellow,
    ));

    rows
}
