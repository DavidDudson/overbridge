//! The panel's frame: where each button sits at a width, which button a cell hits, and the paint that draws it.

use ob_termtext::{Color, box_bottom, box_row, box_top, colorize, dim, fit, inverse, text_width};

use crate::buttons::{Button, buttons};
use crate::model::{Side, Snapshot};

const ESC: char = '\u{1b}';

/// A button set at a cell of the frame: 0-based row and column, and the columns it spans.
/// A column can be negative when a PR row's actions are wider than the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub button: usize,
    pub row: usize,
    pub col: i64,
    pub width: usize,
}

/// A section divider: plain text across one row, no button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub row: usize,
    pub text: String,
}

/// The panel laid out for one width.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Plain text rows, border included.
    pub rows: Vec<String>,
    pub placed: Vec<Placed>,
    pub rules: Vec<Rule>,
    /// The task name set into the top border.
    pub title: String,
    /// The note set into the bottom border.
    pub message: String,
    pub width: usize,
}

fn wide(count: usize) -> i64 {
    i64::try_from(count).unwrap_or(i64::MAX)
}

/// The text of a button: its label, then its key hint when it has one.
#[must_use]
pub fn cell_text(button: &Button) -> String {
    button.key.map_or_else(
        || format!("[ {} ]", button.label),
        |key| format!("[ {} · {key} ]", button.label),
    )
}

fn clip(text: &str, width: usize) -> String {
    fit(text, width).trim_end().to_owned()
}

/// `text` without its colour sequences.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();

    while let Some(letter) = chars.next() {
        if letter == ESC && chars.peek() == Some(&'[') {
            chars.by_ref().find(|skipped| *skipped == 'm');
        } else {
            out.push(letter);
        }
    }

    out
}

/// A button with its text clipped to the panel.
struct Cell {
    button: usize,
    text: String,
}

fn cell_of(button: usize, source: &Button, inner: usize) -> Cell {
    Cell {
        button,
        text: clip(&cell_text(source), inner),
    }
}

fn cells_where(all: &[Button], inner: usize, keep: impl Fn(&Button) -> bool) -> Vec<Cell> {
    all.iter()
        .enumerate()
        .filter(|(_, source)| keep(source))
        .map(|(at, source)| cell_of(at, source, inner))
        .collect()
}

fn width_of(items: &[&Cell]) -> usize {
    items
        .iter()
        .fold(0_usize, |sum, item| {
            sum.saturating_add(text_width(&item.text)).saturating_add(1)
        })
        .saturating_sub(1)
}

/// Where a flow puts its rows: the panel's inner width and the list it appends placed buttons to.
struct Area {
    inner: usize,
    placed: Vec<Placed>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
}

/// The first row of a flow and the columns already taken on it.
#[derive(Clone, Copy)]
struct Start {
    row: usize,
    used: usize,
}

fn flush(line: &[&Cell], align: Align, area: &mut Area, start: Start, row: usize) -> usize {
    if line.is_empty() {
        return row;
    }

    let mut col = match align {
        Align::Left if row == start.row => wide(start.used),
        Align::Left => 0,
        Align::Right => wide(area.inner.saturating_sub(width_of(line))),
    };

    for item in line {
        let width = text_width(&item.text);
        area.placed.push(Placed {
            button: item.button,
            row,
            col,
            width,
        });
        col = col.saturating_add(wide(width)).saturating_add(1);
    }

    row.saturating_add(1)
}

/// Wrap `items` into rows of at most `inner`, the first on `start.row` after `start.used` columns already taken;
/// returns the next free row.
fn flow(items: &[Cell], align: Align, area: &mut Area, start: Start) -> usize {
    let mut row = start.row;
    let mut line: Vec<&Cell> = Vec::new();

    for item in items {
        let base = if align == Align::Left && row == start.row {
            start.used
        } else {
            0
        };
        let mut with = line.clone();
        with.push(item);

        if !line.is_empty() && base.saturating_add(width_of(&with)) > area.inner {
            row = flush(&line, align, area, start, row);
            line.clear();
        }

        line.push(item);
    }

    flush(&line, align, area, start, row)
}

/// One row per level of the work item hierarchy, top level first; returns the rows used.
fn place_item_rows(all: &[Button], area: &mut Area) -> usize {
    let mut rows = 0_usize;

    for (at, source) in all.iter().enumerate() {
        if source.item_row.is_none() {
            continue;
        }

        area.placed.push(Placed {
            button: at,
            row: rows,
            col: 0,
            width: text_width(&clip(&cell_text(source), area.inner)),
        });
        rows = rows.saturating_add(1);
    }

    rows
}

/// One PR row: the PR first, its actions against the right edge.
fn place_pr_row(area: &mut Area, base: usize, main: (usize, &Button), actions: &[Cell]) {
    let refs: Vec<&Cell> = actions.iter().collect();
    let taken = width_of(&refs).saturating_add(if actions.is_empty() { 0 } else { 2 });
    let text = clip(&cell_text(main.1), area.inner.saturating_sub(taken).max(1));
    area.placed.push(Placed {
        button: main.0,
        row: base,
        col: 0,
        width: text_width(&text),
    });
    let mut col = wide(area.inner).saturating_sub(wide(width_of(&refs)));

    for action in actions {
        let width = text_width(&action.text);
        area.placed.push(Placed {
            button: action.button,
            row: base,
            col,
            width,
        });
        col = col.saturating_add(wide(width)).saturating_add(1);
    }
}

/// One row per PR from row `first`; returns the next free row.
fn place_pr_rows(all: &[Button], area: &mut Area, first: usize) -> usize {
    let mut rows: Vec<usize> = Vec::new();

    for row in all.iter().filter_map(|source| source.pr_row) {
        if !rows.contains(&row) {
            rows.push(row);
        }
    }

    let mut base = first;

    for row in rows {
        let group: Vec<(usize, &Button)> = all
            .iter()
            .enumerate()
            .filter(|(_, source)| source.pr_row == Some(row))
            .collect();
        let Some(main) = group.iter().find(|(_, source)| source.side != Side::Right) else {
            continue;
        };
        let actions: Vec<Cell> = group
            .iter()
            .filter(|(at, _)| *at != main.0)
            .map(|(at, source)| cell_of(*at, source, area.inner))
            .collect();

        place_pr_row(area, base, *main, &actions);
        base = base.saturating_add(1);
    }

    base
}

/// The launchers (apps, editor, panes, plain buttons) from row `base`; the divider rows it drew.
fn place_launchers(all: &[Button], area: &mut Area, base: usize, item_rows: usize) -> Vec<Rule> {
    let inner = area.inner;
    let side_cells = |side: Side| {
        cells_where(all, inner, |source| {
            source.pr_row.is_none() && source.item_row.is_none() && source.side == side
        })
    };
    let left = side_cells(Side::Left);
    let right = side_cells(Side::Right);
    let left_refs: Vec<&Cell> = left.iter().collect();
    let right_refs: Vec<&Cell> = right.iter().collect();
    let top = Start { row: base, used: 0 };
    let mut rules = Vec::new();

    if base > item_rows && !right.is_empty() {
        // PR rows above: the launchers get their own section under a divider, so they never read as PR actions
        let next = flow(&left, Align::Left, area, top);
        rules.push(Rule {
            row: next,
            text: actions_rule(inner),
        });
        flow(
            &right,
            Align::Left,
            area,
            Start {
                row: next.saturating_add(1),
                used: 0,
            },
        );
    } else if !left.is_empty()
        && !right.is_empty()
        && width_of(&left_refs)
            .saturating_add(2)
            .saturating_add(width_of(&right_refs))
            <= inner
    {
        flow(&left, Align::Left, area, top);
        flow(&right, Align::Right, area, top);
    } else {
        let next = flow(&left, Align::Left, area, top);
        flow(&right, Align::Right, area, Start { row: next, used: 0 });
    }

    rules
}

/// The divider that heads the launcher section: `── actions ` filled out with rules.
fn actions_rule(width: usize) -> String {
    let head = "── actions ";
    let pad = width.saturating_sub(text_width(head));

    format!("{head}{}", "─".repeat(pad))
}

/// The text of every row of the panel, buttons set at their columns and dividers drawn.
fn content_rows(all: &[Button], area: &Area, rules: &[Rule], height: usize) -> Vec<String> {
    let used = area
        .placed
        .iter()
        .map(|item| item.row.saturating_add(1))
        .max()
        .unwrap_or(0);
    let count = used.max(height.saturating_sub(2)).max(1);

    (0..count)
        .map(|row| {
            let mut text = rules
                .iter()
                .find(|rule| rule.row == row)
                .map_or_else(String::new, |rule| {
                    fit(&rule.text, area.inner).trim_end().to_owned()
                });
            let mut here: Vec<&Placed> =
                area.placed.iter().filter(|item| item.row == row).collect();
            here.sort_by_key(|item| item.col);

            for item in here {
                let pad = item.col.saturating_sub(wide(text_width(&text)));
                text.push_str(&" ".repeat(usize::try_from(pad).unwrap_or(0)));

                if let Some(source) = all.get(item.button) {
                    text.push_str(&clip(&cell_text(source), item.width));
                }
            }

            text
        })
        .collect()
}

/// Lay the panel out for `width` columns inside a rounded frame titled with the task name.
///
/// A row per level of the work item hierarchy, a row per PR, then the launchers; padded to `height` rows, with the
/// message set into the bottom border. Pure, so resizing is just calling it again.
#[must_use]
pub fn layout_top(snap: &Snapshot, width: usize, height: usize) -> Frame {
    let inner = width.saturating_sub(4).max(1);
    let all = buttons(snap);
    let mut area = Area {
        inner,
        placed: Vec::new(),
    };
    let item_rows = place_item_rows(&all, &mut area);
    let base = place_pr_rows(&all, &mut area, item_rows);
    let rules = place_launchers(&all, &mut area, base, item_rows);
    let content = content_rows(&all, &area, &rules, height);
    let task = snap
        .title
        .as_ref()
        .or(snap.headline.as_ref())
        .unwrap_or(&snap.ws);
    let title = snap
        .usage
        .as_ref()
        .map_or_else(|| task.clone(), |usage| format!("{task} · {usage}"));
    let message = snap.message.clone().unwrap_or_default();
    let mut rows = vec![plain(&box_top(&title, width))];
    rows.extend(content.iter().map(|row| plain(&box_row(&fit(row, inner)))));
    rows.push(plain(&box_bottom(width, &message, Color::Yellow)));

    // inside the frame: one row down for the top border, two columns across for the border and padding
    Frame {
        rows,
        placed: area
            .placed
            .iter()
            .map(|item| Placed {
                row: item.row.saturating_add(1),
                col: item.col.saturating_add(2),
                ..*item
            })
            .collect(),
        rules: rules
            .into_iter()
            .map(|rule| Rule {
                row: rule.row.saturating_add(1),
                ..rule
            })
            .collect(),
        title,
        message,
        width,
    }
}

/// The pane height, border included, that shows every button of `snap` at `width` columns.
#[must_use]
pub fn top_rows_needed(snap: &Snapshot, width: usize) -> usize {
    layout_top(snap, width, 0).rows.len()
}

/// The index into `frame.placed` of the button under a 0-based cell, if any.
#[must_use]
pub fn hit(frame: &Frame, col: i64, row: usize) -> Option<usize> {
    frame.placed.iter().position(|item| {
        item.row == row && col >= item.col && col < item.col.saturating_add(wide(item.width))
    })
}

/// The terminal output that draws `frame`: clear, the frame (title bold in the top border, the message in yellow in
/// the bottom one), then each button at its cell in its colour, inverse under `cursor`.
#[must_use]
pub fn paint_top(frame: &Frame, all: &[Button], cursor: usize) -> String {
    let mut parts = vec![format!("{ESC}[H{ESC}[2J")];
    let last = frame.rows.len().saturating_sub(1);
    let blank = box_row(&" ".repeat(frame.width.saturating_sub(4).max(1)));

    for row in 0..frame.rows.len() {
        let line = if row == 0 {
            box_top(&frame.title, frame.width)
        } else if row == last {
            box_bottom(frame.width, &frame.message, Color::Yellow)
        } else {
            blank.clone()
        };
        parts.push(format!("{ESC}[{};1H{line}", row.saturating_add(1)));
    }

    let inner = frame.width.saturating_sub(4).max(1);

    for rule in &frame.rules {
        parts.push(format!(
            "{ESC}[{};3H{}",
            rule.row.saturating_add(1),
            dim(&fit(&rule.text, inner))
        ));
    }

    for (at, item) in frame.placed.iter().enumerate() {
        let Some(source) = all.get(item.button) else {
            continue;
        };
        let text = clip(&cell_text(source), item.width);
        let shown = if at == cursor {
            inverse(&text)
        } else {
            source
                .color
                .map_or_else(|| text.clone(), |color| colorize(&text, color))
        };
        parts.push(format!(
            "{ESC}[{};{}H{shown}",
            item.row.saturating_add(1),
            item.col.saturating_add(1)
        ));
    }

    parts.concat()
}

/// One content row of the frame as styled text: rules dim at the left, each button at its column in its colour,
/// inverse under `cursor`.
fn styled_row(frame: &Frame, all: &[Button], cursor: usize, row: usize) -> String {
    let inner = frame.width.saturating_sub(4).max(1);
    let mut text = frame
        .rules
        .iter()
        .find(|rule| rule.row == row)
        .map_or_else(String::new, |rule| dim(fit(&rule.text, inner).trim_end()));
    let mut used = frame
        .rules
        .iter()
        .find(|rule| rule.row == row)
        .map_or(0, |rule| text_width(fit(&rule.text, inner).trim_end()));
    let mut here: Vec<(usize, &Placed)> = frame
        .placed
        .iter()
        .enumerate()
        .filter(|(_, item)| item.row == row)
        .collect();
    here.sort_by_key(|(_, item)| item.col);

    for (at, item) in here {
        let Some(source) = all.get(item.button) else {
            continue;
        };
        let start = usize::try_from(item.col.saturating_sub(2)).unwrap_or(0);
        let gap = start.saturating_sub(used);
        let room = inner.saturating_sub(used.saturating_add(gap));
        let shown = clip(&cell_text(source), item.width.min(room));
        let width = text_width(&shown);
        let styled = if at == cursor {
            inverse(&shown)
        } else {
            source
                .color
                .map_or_else(|| shown.clone(), |color| colorize(&shown, color))
        };

        text.push_str(&" ".repeat(gap));
        text.push_str(&styled);
        used = used.saturating_add(gap).saturating_add(width);
    }

    text.push_str(&" ".repeat(inner.saturating_sub(used)));

    box_row(&text)
}

/// The screen rows of `frame`: the top border with the title, one row per content row, the bottom border with the message.
#[must_use]
pub fn render_top(frame: &Frame, all: &[Button], cursor: usize) -> Vec<String> {
    let last = frame.rows.len().saturating_sub(1);
    let mut rows = vec![box_top(&frame.title, frame.width)];

    for row in 1..last {
        rows.push(styled_row(frame, all, cursor, row));
    }

    rows.push(box_bottom(frame.width, &frame.message, Color::Yellow));

    rows
}
