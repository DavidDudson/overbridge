//! The lines that draw the turns panel and the "Turn categories" panel (`renderTurns`, `renderCategories` in `src/turns.ts`).

use crate::tty::style::{bold, cell, dim, inverse, text_width};
use crate::viewer::term::fit;

use super::category::{Share, totals};
use super::model::{Row, TurnEntry, TurnsState, compact, duration, percent, selected_index};

/// Rows the header takes.
pub const HEADER_ROWS: usize = 1;

/// The most rows the panel asks for (`ob_mux`'s `TURNS_MAX_ROWS`, which sets the height).
const MAX_ROWS: usize = 12;

const GAP: usize = 2;
const TIME: usize = 5;
const CATEGORY: usize = 12;
const TOOK: usize = 7;
const CONTEXT: usize = 9;
const CALLS: usize = 5;
const CHECKS: usize = 6;
const SIZE: usize = 12;
const FILES: usize = 4;
const DESCRIPTION_MIN: usize = 8;

const FOOTER: &str =
    "j/k move  space expand  e editor  d diff  f focus diff  m mode  c context  t categories";

/// The columns and rows a pane has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PaneSize {
    pub width: usize,
    pub height: usize,
}

/// Where the list is scrolled to and the footer note.
#[derive(Debug, Clone, Copy)]
pub struct View<'note> {
    pub size: PaneSize,
    pub top: usize,
    pub note: Option<&'note str>,
}

/// The rows the panel asks for to show `row_count` list rows: the header, the rows and the footer, capped (the list scrolls past it).
#[must_use]
pub fn wanted_rows(row_count: usize) -> usize {
    MAX_ROWS.min(
        HEADER_ROWS
            .saturating_add(row_count.max(1))
            .saturating_add(1),
    )
}

pub(crate) fn strip_sgr(text: &str) -> String {
    let mut out = String::new();
    let mut skipping = false;

    for letter in text.chars() {
        if skipping {
            skipping = letter != 'm';
        } else if letter == '\u{1b}' {
            skipping = true;
        } else {
            out.push(letter);
        }
    }

    out
}

fn size_text(turn: &TurnEntry) -> String {
    if turn.files.is_empty() {
        "—".to_owned()
    } else {
        format!("+{} −{}", turn.added, turn.deleted)
    }
}

fn context_text(added: Option<i64>) -> String {
    added.map_or_else(
        || "—".to_owned(),
        |count| {
            let sign = if count < 0 { "−" } else { "+" };

            format!("{sign}{}", compact(count.unsigned_abs()))
        },
    )
}

fn header(width: usize, description: usize) -> String {
    let gap = " ".repeat(GAP);
    let head = format!(
        "  {}{gap}{}{gap}{}{gap}{}{gap}{}{gap}{}{gap}{}{gap}{}{gap}{}",
        cell("time", TIME),
        cell("turn", description),
        cell("category", CATEGORY),
        cell("took", TOOK),
        cell("ctx added", CONTEXT),
        cell("tools", CALLS),
        cell("chk", CHECKS),
        cell("diff", SIZE),
        cell("files", FILES)
    );

    bold(&fit(&head, width))
}

fn turn_line(
    turn: &TurnEntry,
    expanded: bool,
    description: usize,
    clock: &dyn Fn(u64) -> String,
) -> String {
    let hm: String = clock(turn.at).chars().take(5).collect();
    let mark = if expanded { "▾" } else { "▸" };
    let checks = if turn.checks > 0 {
        let failed = if turn.failed_checks > 0 {
            format!(" {}✗", turn.failed_checks)
        } else {
            String::new()
        };

        format!("{}{failed}", turn.checks)
    } else {
        String::new()
    };
    let prompt = if turn.running {
        format!("● {}", turn.prompt)
    } else {
        turn.prompt.clone()
    };
    let files = if turn.files.is_empty() {
        String::new()
    } else {
        turn.files.len().to_string()
    };

    [
        format!("{mark} {}", cell(&hm, TIME)),
        cell(&fit(&prompt, description), description),
        cell(turn.category.name(), CATEGORY),
        cell(&duration(turn.duration_ms), TOOK),
        cell(&context_text(turn.context_added), CONTEXT),
        cell(&turn.calls.to_string(), CALLS),
        cell(&checks, CHECKS),
        cell(&size_text(turn), SIZE),
        cell(&files, FILES),
    ]
    .join(&" ".repeat(GAP))
}

/// The panel's lines: a header, the rows from `top`, a footer. Row `i` of `rows` is drawn at line `i - top + 1`.
#[must_use]
pub fn turns(
    rows: &[Row<'_>],
    state: &TurnsState,
    view: &View<'_>,
    clock: &dyn Fn(u64) -> String,
) -> Vec<String> {
    let View {
        size: PaneSize { width, height },
        top,
        note,
    } = *view;
    let fixed = (TIME + CATEGORY + TOOK + CONTEXT + CALLS + CHECKS + SIZE + FILES) + 8 * GAP + 2;
    let description = DESCRIPTION_MIN.max(width.saturating_sub(fixed));
    let mut out = vec![header(width, description)];
    let selected = selected_index(rows, state.sel.as_ref());
    let body = height.saturating_sub(HEADER_ROWS + 1).max(1);

    for (index, row) in rows.iter().enumerate().skip(top).take(body) {
        let line = match row {
            Row::Turn { turn, expanded } => turn_line(turn, *expanded, description, clock),
            Row::File { file, .. } => format!(
                "    {}  \u{1b}[32m+{}\u{1b}[0m \u{1b}[31m−{}\u{1b}[0m",
                fit(
                    &format!("{}/{}", file.repo, file.path),
                    width.saturating_sub(22).max(4)
                ),
                file.added,
                file.deleted
            ),
            Row::Detail { text, .. } => dim(&format!("    {text}")),
        };
        let plain = strip_sgr(&line);
        let padded = format!(
            "{line}{}",
            " ".repeat(width.saturating_sub(text_width(&plain)))
        );

        out.push(if index == selected {
            inverse(&strip_sgr(&padded))
        } else {
            padded
        });
    }

    while out.len() < height.saturating_sub(1) {
        out.push(String::new());
    }

    out.push(dim(&fit(note.unwrap_or(FOOTER), width)));

    out
}

fn column(text: &str, width: usize) -> String {
    format!("{text:>width$}")
}

/// The "Turn categories" panel: turns, time and tokens per category over the entries, with a total.
#[must_use]
pub fn categories(entries: &[TurnEntry], width: usize, height: usize) -> Vec<String> {
    let counted: Vec<_> = entries.iter().map(TurnEntry::counted).collect();
    let (rows, total) = totals(&counted);
    let line = |name: &str, row: &Share| {
        format!(
            "  {}{}{}{}{}{}{}",
            cell(name, 14),
            column(&row.turns.to_string(), 6),
            column(&duration(row.ms), 9),
            column(&percent(row.ms, total.ms), 6),
            column(&compact(row.tokens), 9),
            column(&percent(row.tokens, total.tokens), 6),
            column(&compact(row.output), 9)
        )
    };
    let plural = if entries.len() == 1 { "" } else { "s" };
    let heading = format!(
        "  {}{}{}{}{}{}{}",
        cell("category", 14),
        column("turns", 6),
        column("time", 9),
        column("%", 6),
        column("tokens", 9),
        column("%", 6),
        column("output", 9)
    );
    let mut out = vec![
        bold(&fit(
            &format!("Turn categories · last {} turn{plural}", entries.len()),
            width,
        )),
        bold(&fit(&heading, width)),
    ];

    out.extend(
        rows.iter()
            .map(|row| fit(&line(row.category.name(), row), width)),
    );
    out.push(bold(&fit(&line("total", &total), width)));

    while out.len() < height.saturating_sub(1) {
        out.push(String::new());
    }

    out.push(dim(&fit(
        "t back to turns · tokens are context plus output. Running turns have none yet",
        width,
    )));
    out.truncate(height);

    out
}
