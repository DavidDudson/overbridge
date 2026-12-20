//! The Pull Requests table: my PRs in sections by stage, each with what to do next (`src/prs-view.ts`). Pure, so the goldens
//! recorded from the TypeScript pin it.

use ob_decor::{
    FieldColumn, field_cells, field_columns, field_header, painted_tail, plain_cell, title_cell,
};
use ob_termtext::{
    Color, bold, box_bottom, box_row, box_top, cell, colorize, dim, fit, inverse, text_width,
};

use crate::row::PrRow;
use crate::stacks::{own_row, prs_in, stack_prefix, with_layers, without_layers};
use crate::stage::{PrAction, Stage, mergeability, needs_me, next_of, sections_of, stage_of};
use crate::time::age;
use crate::ui::{ViewState, Watch, WatchEntry, WatchMark, WsCell};

/// Rows the frame uses besides the PR rows: top border, header, legend, bottom border, and the detail line.
pub const PRS_CHROME: usize = 5;

const NEXT_WIDTH: usize = 20;
const MERGE_WIDTH: usize = 8;
const WS_WIDTH: usize = 12;
const BEFORE_WIDTH: usize = 42;
const MIN_TITLE: usize = 12;
const EMPTY: &str = "no open PRs of yours";
const LEGEND: &str =
    "j/k move   g/G ends   ␣ stack   o open in browser   x silence   r refresh   q quit";
const WATCHING_ICON: &str = "\u{f06d0}";
const IDLE_ICON: &str = "\u{f04b2}";
const ALERT_ICON: &str = "\u{f0028}";
const MUTED_ICON: &str = "\u{f009b}";
const WORKING: [&str; 3] = ["busy", "bg", "waiting"];

/// One screen line of the list: a section header, or the PR at `Row` of the ordered rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line<H> {
    Header { head: H, count: usize },
    Row(usize),
}

fn sections_with_layers(rows: &[PrRow]) -> Vec<(Stage, Vec<PrRow>)> {
    sections_of(&without_layers(rows))
        .into_iter()
        .map(|(stage, found)| (stage, with_layers(&found, rows)))
        .collect()
}

/// The ordered rows as screen lines: a header before each stage's rows, counting every PR a folded stack holds.
#[must_use]
pub fn lines_of(rows: &[PrRow]) -> Vec<Line<Stage>> {
    let mut out = Vec::new();
    let mut at = 0_usize;

    for (stage, found) in sections_with_layers(rows) {
        out.push(Line::Header {
            head: stage,
            count: prs_in(&found),
        });

        for _ in &found {
            out.push(Line::Row(at));
            at = at.saturating_add(1);
        }
    }

    out
}

/// Cursor order: rows grouped by stage, each keeping the order the search gave, a stack's layers under its bottom PR.
#[must_use]
pub fn order(rows: &[PrRow]) -> Vec<PrRow> {
    sections_with_layers(rows)
        .into_iter()
        .flat_map(|(_, found)| found)
        .collect()
}

/// The line offset that keeps row `selected`, and its header when it leads a section, in `body` lines.
#[must_use]
pub fn scroll_lines<H: PartialEq>(
    lines: &[Line<H>],
    selected: usize,
    offset: usize,
    body: usize,
) -> usize {
    let Some(at) = lines.iter().position(|line| *line == Line::Row(selected)) else {
        return 0;
    };
    let leads = at > 0
        && lines
            .get(at.saturating_sub(1))
            .is_some_and(|line| matches!(line, Line::Header { .. }));
    let top = if leads { at.saturating_sub(1) } else { at };
    let mut next = offset;

    if top < next {
        next = top;
    }

    if at >= next.saturating_add(body) {
        next = at.saturating_add(1).saturating_sub(body);
    }

    next.min(lines.len().saturating_sub(body))
}

/// The scroll offset for the ordered `rows`.
#[must_use]
pub fn scroll(rows: &[PrRow], selected: usize, offset: usize, body: usize) -> usize {
    scroll_lines(&lines_of(rows), selected, offset, body)
}

/// Whether anything on screen moves: a conflict pulses.
#[must_use]
pub fn animated(rows: &[PrRow]) -> bool {
    rows.iter().any(is_conflict)
}

/// Screen lines the rows take, section headers included.
#[must_use]
pub fn line_count(rows: &[PrRow]) -> usize {
    lines_of(rows).len()
}

fn is_conflict(row: &PrRow) -> bool {
    row.mergeable.as_deref() == Some("CONFLICTING")
}

fn bot_icon(row: &PrRow, name: &str) -> &'static str {
    let state = row
        .bots
        .iter()
        .flatten()
        .find(|bot| bot.name == name)
        .map(|bot| bot.state.as_str());

    match state {
        None => "·",
        Some("reviewing") => "\u{f0996}",
        Some("reviewed") => "\u{f05e0}",
        Some("changes" | "failed") => ALERT_ICON,
        Some("comments") => "\u{f0188}",
        Some("limited") => "\u{f073a}",
        Some(_) => "\u{f0766}",
    }
}

const fn watch_icon(mark: Option<&WatchMark>) -> &'static str {
    match mark {
        Some(WatchMark::Watching) => WATCHING_ICON,
        Some(WatchMark::Paused) => IDLE_ICON,
        Some(WatchMark::Stuck) => ALERT_ICON,
        None => "",
    }
}

fn watch_legend(mark: Option<WatchMark>) -> Vec<String> {
    match mark {
        Some(WatchMark::Watching | WatchMark::Stuck) => {
            vec!["W wake".to_owned(), "w pause watch".to_owned()]
        }
        Some(WatchMark::Paused) => vec!["W wake".to_owned(), "w resume watch".to_owned()],
        None => Vec::new(),
    }
}

/// The footer legend: the keys that act on the selected row first, then the movement keys.
#[must_use]
pub fn legend_for(row: Option<&PrRow>, mark: Option<WatchMark>, bound: &str) -> String {
    let mut parts: Vec<String> = match row {
        Some(found) if !PrRow::flag(found.merged) => crate::stage::actions_of(found)
            .into_iter()
            .map(|action: PrAction| {
                let (key, word) = action.key();

                format!("{key} {word}")
            })
            .chain(watch_legend(mark))
            .collect(),
        _ => Vec::new(),
    };

    parts.push(LEGEND.to_owned());

    if !bound.is_empty() {
        parts.push(bound.to_owned());
    }

    parts.join("   ")
}

fn checked_label(checked_at: Option<i64>, now_ms: i64) -> String {
    let Some(at) = checked_at else {
        return String::new();
    };

    if now_ms.saturating_sub(at) < 60_000 {
        return "checked just now".to_owned();
    }

    let iso_age = age_of_ms(at, now_ms);

    format!("checked {iso_age} ago")
}

fn age_of_ms(at: i64, now_ms: i64) -> String {
    let minutes = now_ms.saturating_sub(at) / 60_000;

    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 60 * 24 {
        format!("{}h", minutes / 60)
    } else {
        format!("{}d", minutes / 60 / 24)
    }
}

/// What a watch trigger's reason asks the workspace to do, in the words the summary uses.
fn doing_of(fired_for: Option<&str>) -> &'static str {
    let why = fired_for.unwrap_or("").to_lowercase();

    if why.contains("conflict") {
        "resolving conflicts"
    } else if why.contains("ci") {
        "fixing CI"
    } else {
        "handling feedback"
    }
}

/// How many watched workspaces are at work on a trigger, by what they do: `2 resolving conflicts, 1 fixing CI`.
fn watch_activity(watch: &Watch, workspaces: &std::collections::HashMap<String, WsCell>) -> String {
    let mut counts: Vec<(&'static str, usize)> = Vec::new();

    for (url, entry) in &watch.entries {
        let working = workspaces.get(url).is_some_and(|found| {
            found.watch_turn
                && found
                    .state
                    .as_deref()
                    .is_some_and(|state| WORKING.contains(&state))
        });

        if !working || entry.paused.is_some() {
            continue;
        }

        let what = doing_of(entry.fired_for.as_deref());

        match counts.iter_mut().find(|(have, _)| *have == what) {
            Some((_, count)) => *count = count.saturating_add(1),
            None => counts.push((what, 1)),
        }
    }

    counts
        .iter()
        .map(|(what, count)| format!("{count} {what}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The bottom border's watch part: how many PRs are watched and when the watch tick last ran.
fn watch_summary(ui: &ViewState<'_>) -> Vec<String> {
    let empty = Watch::default();
    let watch = ui.watch.unwrap_or(&empty);
    let watching = watch
        .marks
        .values()
        .filter(|mark| **mark != WatchMark::Paused)
        .count();
    let checked = checked_label(watch.checked_at, ui.now_ms);
    let doing = watch_activity(watch, ui.workspaces);

    if watching == 0 && checked.is_empty() {
        return Vec::new();
    }

    let head = [format!("{WATCHING_ICON} {watching}"), checked]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut out = vec![head];

    if !doing.is_empty() {
        out.push(doing);
    }

    out
}

fn ago(iso: &str, now_ms: i64) -> String {
    let found = age(iso, now_ms);

    if found.is_empty() || found == "0m" {
        "just now".to_owned()
    } else {
        format!("{found} ago")
    }
}

fn watch_part(entry: &WatchEntry, now_ms: i64) -> String {
    if let Some(paused) = &entry.paused {
        return format!("watch paused {}", ago(paused, now_ms));
    }

    if let Some(failure) = &entry.failure {
        let when = entry
            .failed_at
            .as_ref()
            .map_or_else(String::new, |at| format!(" {}", ago(at, now_ms)));

        return format!("watch: delivery failed{when}: {failure}");
    }

    if let Some(fired) = &entry.fired_at {
        let reason = entry.fired_for.as_deref();

        return format!(
            "watch: {} ({}) since {}",
            doing_of(reason),
            reason.unwrap_or("trigger"),
            ago(fired, now_ms)
        );
    }

    format!(
        "watching since {}, nothing fired yet",
        ago(&entry.since, now_ms)
    )
}

fn workspace_part(found: &WsCell) -> String {
    let state = if found.asleep {
        "removed, recreated on a trigger".to_owned()
    } else if found.iceboxed {
        "iceboxed".to_owned()
    } else {
        let digit = found
            .digit
            .map_or_else(String::new, |digit| format!("#{digit} "));

        format!(
            "{digit}{}",
            found.state.as_deref().unwrap_or("no agent state")
        )
    };

    format!("workspace {}: {state}", found.ws)
}

/// The detail line for the selected PR: what the watch did with it and what its workspace is doing.
#[must_use]
pub fn detail_line(row: Option<&PrRow>, ui: &ViewState<'_>) -> String {
    let Some(found) = row.filter(|found| !PrRow::flag(found.merged)) else {
        return String::new();
    };
    let watch = ui
        .watch
        .and_then(|watch| watch.entries.iter().find(|(url, _)| *url == found.url))
        .map(|(_, entry)| watch_part(entry, ui.now_ms));
    let workspace = ui.workspaces.get(&found.url).map(workspace_part);

    [watch, workspace]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The workspace column: hotkey number, state glyph and state; empty when no workspace holds the PR.
fn ws_text(found: Option<&WsCell>) -> String {
    let Some(found) = found else {
        return String::new();
    };

    if found.asleep {
        return "asleep".to_owned();
    }

    if found.iceboxed {
        return "iced".to_owned();
    }

    let digit = found
        .digit
        .map_or_else(|| "?".to_owned(), |digit| digit.to_string());

    format!(
        "{digit} {} {}",
        found.glyph,
        found.state.as_deref().unwrap_or("?")
    )
}

struct Layout {
    inner: usize,
    /// The columns the merge and workspace cells take, with their gaps.
    optional: usize,
    show_merge: bool,
    show_ws: bool,
    fields: Vec<FieldColumn>,
}

fn layout_of(ui: &ViewState<'_>) -> Layout {
    let inner = ui.width.saturating_sub(4);
    // a narrow pane drops the workspace column first, then the merge one, so a row never runs past the frame
    let fixed = BEFORE_WIDTH + NEXT_WIDTH + 2;
    let room = inner.saturating_sub(fixed).saturating_sub(MIN_TITLE);
    let show_merge = room > MERGE_WIDTH;
    let show_ws = show_merge && room >= MERGE_WIDTH + WS_WIDTH + 2;
    let merge_cols = if show_merge {
        MERGE_WIDTH.saturating_add(1)
    } else {
        0
    };
    let ws_cols = if show_ws {
        WS_WIDTH.saturating_add(1)
    } else {
        0
    };
    let optional = merge_cols.saturating_add(ws_cols);
    let fields = field_columns(
        ui.decor,
        inner.saturating_sub(fixed).saturating_sub(optional),
        MIN_TITLE,
    );

    Layout {
        inner,
        optional,
        show_merge,
        show_ws,
        fields,
    }
}

fn head_row(layout: &Layout) -> String {
    let merge = if layout.show_merge {
        format!("{} ", cell("merge", MERGE_WIDTH))
    } else {
        String::new()
    };
    let workspace = if layout.show_ws {
        format!("{} ", cell("workspace", WS_WIDTH))
    } else {
        String::new()
    };
    let head = format!(
        "{} {} {} {} {} {} {merge}{workspace}{} {}title",
        cell("repo", 20),
        cell("#", 5),
        cell("", 2),
        cell("cop", 3),
        cell("rab", 3),
        cell("age", 4),
        cell("next", NEXT_WIDTH),
        field_header(&layout.fields),
    );

    box_row(&dim(&fit(&head, layout.inner)))
}

fn section_row(stage: Stage, count: usize, layout: &Layout, now_ms: i64) -> String {
    let look = stage.look();
    let icon = match look.alt {
        Some(alt) if stage == Stage::Conflict && (now_ms / 500) % 2 != 0 => alt,
        _ => look.icon,
    };
    let text = fit(&format!("{icon} {} ({count})", look.title), layout.inner);

    box_row(&if stage == Stage::Merged {
        dim(&text)
    } else {
        bold(&colorize(&text, look.color))
    })
}

fn merge_color(ok: bool, label: &str) -> Color {
    if ok {
        Color::Green
    } else if label == "conflict" {
        Color::Red
    } else {
        Color::Grey
    }
}

fn pr_row(row: &PrRow, selected: bool, layout: &Layout, ui: &ViewState<'_>) -> String {
    let quiet = row.draft || PrRow::flag(row.merged) || ui.silenced.contains(&row.url);
    let next_cell = cell(&next_of(row), NEXT_WIDTH);
    let (merge_ok, merge_label) = mergeability(row);
    let merge_cell = cell(&merge_label, MERGE_WIDTH);
    let ws_cell = if layout.show_ws {
        format!(
            "{} ",
            cell(
                &fit(&ws_text(ui.workspaces.get(&row.url)), WS_WIDTH),
                WS_WIDTH
            )
        )
    } else {
        String::new()
    };
    let mark = ui.watch.and_then(|watch| watch.marks.get(&row.url));
    let repo: String = row.repo.chars().take(20).collect();
    let before = [
        cell(&repo, 20),
        cell(&row.number.to_string(), 5),
        cell(watch_icon(mark), 2),
        cell(bot_icon(row, "Copilot"), 3),
        cell(bot_icon(row, "CodeRabbit"), 3),
        cell(&age(&row.updated_at, ui.now_ms), 4),
    ]
    .join(" ");
    let extra = ui.decor.and_then(|decor| decor.rows.get(&row.url));
    let cells = field_cells(&layout.fields, extra);
    let title_width = layout
        .inner
        .saturating_sub(text_width(&before))
        .saturating_sub(NEXT_WIDTH + 2)
        .saturating_sub(layout.optional)
        .saturating_sub(text_width(&cells));
    let silenced = ui.silenced.contains(&row.url);
    let shown = format!("{}{}", stack_prefix(row), row.title);
    let shown = if silenced {
        format!("{MUTED_ICON} {shown}")
    } else {
        shown
    };
    let badges = extra.map_or(&[][..], |decor| decor.badges.as_slice());
    let titled = title_cell(&shown, badges, title_width);
    let draw = |next_text: &str, merge_text: &str, title: &str| {
        let merge = if layout.show_merge {
            format!("{merge_text} ")
        } else {
            String::new()
        };

        format!("{before} {merge}{ws_cell}{next_text} {cells}{title}")
    };

    if selected {
        return box_row(&inverse(&draw(
            &next_cell,
            &merge_cell,
            &plain_cell(&titled),
        )));
    }

    if quiet {
        return box_row(&dim(&draw(&next_cell, &merge_cell, &plain_cell(&titled))));
    }

    let next_text = if needs_me(row) {
        bold(&colorize(&next_cell, stage_of(row).look().color))
    } else {
        dim(&next_cell)
    };
    let tail = if titled.badges.is_empty() {
        String::new()
    } else {
        painted_tail(&titled)
    };

    box_row(&format!(
        "{}{tail}",
        draw(
            &next_text,
            &colorize(&merge_cell, merge_color(merge_ok, &merge_label)),
            &titled.title
        )
    ))
}

fn message_row(rows: &[PrRow], ui: &ViewState<'_>, inner: usize) -> String {
    let chosen = rows.get(ui.selected);

    if ui.message.starts_with("error: ") {
        return box_row(&colorize(&fit(ui.message, inner), Color::Red));
    }

    if !ui.message.is_empty() {
        return box_row(&bold(&fit(ui.message, inner)));
    }

    let mark = chosen
        .and_then(|found| ui.watch.and_then(|watch| watch.marks.get(&found.url)))
        .copied();

    box_row(&dim(&fit(
        &legend_for(chosen.map(own_row), mark, ui.bound),
        inner,
    )))
}

fn bottom_row(rows: &[PrRow], ui: &ViewState<'_>) -> String {
    let open: Vec<PrRow> = rows
        .iter()
        .filter(|row| !PrRow::flag(row.merged))
        .cloned()
        .collect();
    let conflicts = open.iter().filter(|row| is_conflict(row)).count();
    let mine = open.iter().filter(|row| needs_me(row)).count();
    let mut parts = vec![format!("{} open", prs_in(&open))];

    if mine > 0 {
        parts.push(format!("{mine} need you"));
    }

    if conflicts > 0 {
        parts.push(format!("{conflicts} conflicting"));
    }

    parts.extend(watch_summary(ui));

    box_bottom(
        ui.width,
        &parts.join(" · "),
        if conflicts > 0 {
            Color::Red
        } else {
            Color::Yellow
        },
    )
}

/// The Pull Requests panel as screen rows: PRs in sections by stage, each with what to do next. `rows` are in cursor order.
#[must_use]
pub fn render(rows: &[PrRow], ui: &ViewState<'_>) -> Vec<String> {
    let layout = layout_of(ui);
    let body = ui.height.saturating_sub(PRS_CHROME).max(1);
    let mut out = vec![box_top("Pull Requests", ui.width), head_row(&layout)];
    let visible: Vec<Line<Stage>> = lines_of(rows)
        .into_iter()
        .skip(ui.offset)
        .take(body)
        .collect();

    for line in &visible {
        match line {
            Line::Header { head: stage, count } => {
                out.push(section_row(*stage, *count, &layout, ui.now_ms));
            }
            Line::Row(at) => {
                if let Some(row) = rows.get(*at) {
                    out.push(pr_row(row, *at == ui.selected, &layout, ui));
                }
            }
        }
    }

    for at in visible.len()..body {
        out.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(EMPTY, layout.inner))
        } else {
            fit("", layout.inner)
        }));
    }

    out.push(box_row(&fit(
        &detail_line(rows.get(ui.selected), ui),
        layout.inner,
    )));
    out.push(message_row(rows, ui, layout.inner));
    out.push(bottom_row(rows, ui));

    out
}
