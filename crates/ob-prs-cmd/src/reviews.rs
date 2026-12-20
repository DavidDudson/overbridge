//! The reviews table of the Pull Requests tab (`src/reviews-view.ts`).
//!
//! The requests asked of you sit above those asked of your teams, each under its own header. Pure, so the goldens
//! recorded from the TypeScript pin it.

use ob_decor::{FieldColumn, field_columns, painted_tail, plain_cell, title_cell};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, colorize, dim, fit, inverse};

use crate::anim::{alternate, spinner};
use crate::prs_view::{Line, scroll_lines};
use crate::row::PrRow;
use crate::sort::SortMode;
use crate::stacks::{prs_in, stack_prefix, with_layers, without_layers};
use crate::time::{age, parse_iso_ms};
use crate::ui::ViewState;

/// Rows the frame uses besides the PR rows: top border, header, legend and bottom border.
pub const CHROME: usize = 4;

const MIN_TITLE: usize = 16;
const EMPTY: &str = "nothing waiting for your review";
const MUTED_ICON: &str = "\u{f009b}";
const OK: &str = "\u{f05e0}";
const ALERT: &str = "\u{f0028}";
const PENDING: &str = "\u{f0996}";
const UNKNOWN: &str = "\u{f0766}";
const FLASH: &str = "\u{f0241}";
const FIRE: &str = "\u{f0238}";
const COMMENTS: &str = "\u{f0188}";
const LIMITED: &str = "\u{f073a}";

/// Which of the two tables a request is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Direct,
    Team,
}

impl Group {
    const fn title(self) -> &'static str {
        match self {
            Self::Direct => "Asked of me",
            Self::Team => "Asked of my teams",
        }
    }

    const fn unit(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Team => "via teams",
        }
    }

    const fn color(self) -> Color {
        match self {
            Self::Direct => Color::Cyan,
            Self::Team => Color::Yellow,
        }
    }
}

/// What the reviews table draws: the shared view state and how the rows are sorted, which the legend names.
#[derive(Debug, Clone, Copy)]
pub struct State<'view> {
    pub view: ViewState<'view>,
    pub sort: SortMode,
}

fn group_of(row: &PrRow) -> Option<Group> {
    match row.group.as_deref() {
        None | Some("direct") => Some(Group::Direct),
        Some("team") => Some(Group::Team),
        Some(_) => None,
    }
}

/// The rows split into the two tables, each keeping the order of `rows`; an expanded stack's layers stay under its bottom
/// PR's table.
#[must_use]
pub fn split(rows: &[PrRow]) -> (Vec<PrRow>, Vec<PrRow>) {
    let leads = without_layers(rows);
    let of = |group: Group| -> Vec<PrRow> {
        let found: Vec<PrRow> = leads
            .iter()
            .filter(|row| group_of(row) == Some(group))
            .cloned()
            .collect();

        with_layers(&found, rows)
    };

    (of(Group::Direct), of(Group::Team))
}

/// Cursor order: the direct table, then the team table.
#[must_use]
pub fn order(rows: &[PrRow]) -> Vec<PrRow> {
    let (direct, team) = split(rows);

    direct.into_iter().chain(team).collect()
}

/// The ordered rows as screen lines: a header before each table that has rows, direct requests first.
#[must_use]
pub fn lines_of(rows: &[PrRow]) -> Vec<Line<Group>> {
    let (direct, team) = split(rows);
    let mut out = Vec::new();
    let mut at = 0_usize;

    for (head, list) in [(Group::Direct, direct), (Group::Team, team)] {
        if list.is_empty() {
            continue;
        }

        out.push(Line::Header {
            head,
            count: prs_in(&list),
        });

        for _ in &list {
            out.push(Line::Row(at));
            at = at.saturating_add(1);
        }
    }

    out
}

/// The line offset that keeps row `selected` and its header in `body` lines.
#[must_use]
pub fn scroll(rows: &[PrRow], selected: usize, offset: usize, body: usize) -> usize {
    scroll_lines(&lines_of(rows), selected, offset, body)
}

/// Screen lines the rows take, headers included.
#[must_use]
pub fn line_count(rows: &[PrRow]) -> usize {
    lines_of(rows).len()
}

/// Whether anything on screen moves: a preparing review, a conflict, running checks or a reviewing bot.
#[must_use]
pub fn animated(rows: &[PrRow]) -> bool {
    rows.iter().any(|row| {
        row.review
            .as_ref()
            .is_some_and(|review| review.status == "preparing")
            || row.mergeable.as_deref() == Some("CONFLICTING")
            || row.ci.as_deref() == Some("pending")
            || row
                .bots
                .iter()
                .flatten()
                .any(|bot| bot.state == "reviewing")
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Merge,
    Repo,
    Num,
    Ci,
    Copilot,
    Rabbit,
    Env,
    Via,
    Author,
    Age,
}

#[derive(Clone, Copy)]
struct Column {
    key: Key,
    title: &'static str,
    width: usize,
    /// When the title would be too narrow, columns with a drop order go, lowest first.
    drop: Option<u8>,
}

const fn column(key: Key, title: &'static str, width: usize, drop: Option<u8>) -> Column {
    Column {
        key,
        title,
        width,
        drop,
    }
}

/// Both tables use these, so every column lines up from one table to the next.
const COLUMNS: [Column; 10] = [
    column(Key::Merge, "merge", 11, None),
    column(Key::Repo, "repo", 18, None),
    column(Key::Num, "#", 5, None),
    column(Key::Ci, "ci", 3, None),
    column(Key::Copilot, "copilot", 7, None),
    column(Key::Rabbit, "rabbit", 7, None),
    column(Key::Env, "review", 8, Some(4)),
    column(Key::Via, "asked via", 14, Some(2)),
    column(Key::Author, "author", 10, Some(1)),
    column(Key::Age, "age", 4, Some(3)),
];

fn used(columns: &[Column]) -> usize {
    columns.iter().fold(0, |sum, found| {
        sum.saturating_add(found.width).saturating_add(1)
    })
}

/// The columns that fit in `inner` columns while leaving the title `MIN_TITLE`.
fn columns_for(inner: usize) -> Vec<Column> {
    let mut columns = COLUMNS.to_vec();

    while inner < used(&columns).saturating_add(MIN_TITLE) {
        let next = columns
            .iter()
            .enumerate()
            .filter_map(|(at, found)| found.drop.map(|drop| (drop, at)))
            .min()
            .map(|(_, at)| at);

        let Some(at) = next else {
            break;
        };

        columns.remove(at);
    }

    columns
}

struct Cell {
    text: String,
    color: Option<Color>,
}

fn cell(text: impl Into<String>, color: Color) -> Cell {
    Cell {
        text: text.into(),
        color: Some(color),
    }
}

fn age_color(iso: &str, now_ms: i64) -> Color {
    let days = parse_iso_ms(iso).map(|at| now_ms.saturating_sub(at) / 86_400_000);

    match days {
        None | Some(..=0) => Color::Green,
        Some(1 | 2) => Color::Yellow,
        Some(_) => Color::Red,
    }
}

fn bot_cell(row: &PrRow, name: &str, now_ms: i64) -> Cell {
    let Some(bot) = row.bots.iter().flatten().find(|found| found.name == name) else {
        return cell(if name == "CodeRabbit" { "" } else { UNKNOWN }, Color::Grey);
    };
    let (icon, color) = match bot.state.as_str() {
        "reviewing" => (PENDING, Color::Yellow),
        "reviewed" => (OK, Color::Green),
        "changes" | "failed" => (ALERT, Color::Red),
        "comments" => (COMMENTS, Color::Blue),
        "limited" => (LIMITED, Color::Yellow),
        _ => (UNKNOWN, Color::Grey),
    };
    let detail = bot.detail.as_deref().unwrap_or("");

    if bot.state == "reviewing" {
        return cell(
            format!("{} {detail}", spinner(now_ms)).trim().to_owned(),
            color,
        );
    }

    cell(
        if detail.is_empty() {
            icon.to_owned()
        } else {
            format!("{icon} {detail}")
        },
        color,
    )
}

fn env_cell(row: &PrRow, now_ms: i64) -> Cell {
    let Some(review) = &row.review else {
        return cell("", Color::Grey);
    };

    match review.status.as_str() {
        "queued" => cell("· queued", Color::Grey),
        "preparing" => cell(format!("{} prep", spinner(now_ms)), Color::Yellow),
        "ready" => cell(
            format!("● {}/{}", review.kept, review.total),
            if review.total == 0 {
                Color::Green
            } else {
                Color::Cyan
            },
        ),
        "approved" => cell("✓ approved", Color::Green),
        _ => cell("✓ posted", Color::Green),
    }
}

fn merge_cell(row: &PrRow, now_ms: i64) -> Cell {
    match row.mergeable.as_deref() {
        Some("CONFLICTING") => cell(
            format!("{} conflict", alternate(FLASH, FIRE, now_ms)),
            Color::Red,
        ),
        Some("MERGEABLE") => cell(format!("{OK} clean"), Color::Green),
        _ => cell(format!("{UNKNOWN} unknown"), Color::Grey),
    }
}

fn ci_cell(row: &PrRow, now_ms: i64) -> Cell {
    match row.ci.as_deref() {
        Some("success") => cell(OK, Color::Green),
        Some("failure") => cell(ALERT, Color::Red),
        Some("pending") => cell(spinner(now_ms), Color::Yellow),
        _ => cell(UNKNOWN, Color::Grey),
    }
}

/// `org/core, org/infra` as `core, infra`: the filter keeps one owner, so the org is noise.
fn team_names(via: Option<&str>) -> String {
    match via {
        Some(names) if !names.is_empty() => names
            .split(", ")
            .map(|team| team.rsplit('/').next().unwrap_or(team))
            .collect::<Vec<_>>()
            .join(", "),
        _ => "team".to_owned(),
    }
}

fn via_cell(row: &PrRow) -> Cell {
    if row.group.as_deref() == Some("team") {
        cell(team_names(row.via.as_deref()), Color::Yellow)
    } else {
        cell("you", Color::Green)
    }
}

fn cell_of(key: Key, row: &PrRow, now_ms: i64) -> Cell {
    match key {
        Key::Merge => merge_cell(row, now_ms),
        Key::Repo => cell(row.repo.clone(), Color::Cyan),
        Key::Num => cell(row.number.to_string(), Color::Grey),
        Key::Ci => ci_cell(row, now_ms),
        Key::Copilot => bot_cell(row, "Copilot", now_ms),
        Key::Rabbit => bot_cell(row, "CodeRabbit", now_ms),
        Key::Env => env_cell(row, now_ms),
        Key::Via => via_cell(row),
        Key::Author => cell(row.author.clone(), Color::Purple),
        Key::Age => cell(
            age(&row.updated_at, now_ms),
            age_color(&row.updated_at, now_ms),
        ),
    }
}

fn paint(found: &Cell, quiet: bool) -> String {
    let text = found
        .color
        .map_or_else(|| found.text.clone(), |color| colorize(&found.text, color));

    if quiet { dim(&text) } else { text }
}

fn fields_used(fields: &[FieldColumn]) -> usize {
    fields.iter().fold(0, |sum, found| {
        sum.saturating_add(found.width).saturating_add(1)
    })
}

struct Frame<'frame> {
    inner: usize,
    columns: &'frame [Column],
    fields: &'frame [FieldColumn],
    state: &'frame ViewState<'frame>,
}

fn row_text(row: &PrRow, selected: bool, frame: &Frame<'_>) -> String {
    let now_ms = frame.state.now_ms;
    let silenced = frame.state.silenced.contains(&row.url);
    let extra = frame.state.decor.and_then(|decor| decor.rows.get(&row.url));
    let title_width = frame
        .inner
        .saturating_sub(used(frame.columns))
        .saturating_sub(fields_used(frame.fields))
        .max(1);
    let shown = format!("{}{}", stack_prefix(row), row.title);
    let shown = if silenced {
        format!("{MUTED_ICON} {shown}")
    } else {
        shown
    };
    let badges = extra.map_or(&[][..], |decor| decor.badges.as_slice());
    let titled = title_cell(&shown, badges, title_width);
    let mut parts: Vec<Cell> = frame
        .columns
        .iter()
        .map(|found| {
            let drawn = cell_of(found.key, row, now_ms);

            Cell {
                text: fit(&drawn.text, found.width),
                color: drawn.color,
            }
        })
        .collect();

    parts.extend(frame.fields.iter().map(|found| {
        let said = extra
            .and_then(|decor| decor.fields.iter().find(|(name, _)| *name == found.name))
            .map_or("", |(_, said)| said.as_str());

        Cell {
            text: fit(said, found.width),
            color: None,
        }
    }));

    if selected {
        let lead: Vec<&str> = parts.iter().map(|found| found.text.as_str()).collect();

        return inverse(&format!("{} {}", lead.join(" "), plain_cell(&titled)));
    }

    let quiet = row.draft || silenced;

    parts.push(Cell {
        text: titled.title.clone(),
        color: None,
    });

    let drawn: Vec<String> = parts.iter().map(|found| paint(found, quiet)).collect();
    let tail = if titled.badges.is_empty() {
        String::new()
    } else if quiet {
        dim(plain_cell(&titled)
            .strip_prefix(titled.title.as_str())
            .unwrap_or_default())
    } else {
        painted_tail(&titled)
    };

    format!("{}{tail}", drawn.join(" "))
}

fn head_text(columns: &[Column], fields: &[FieldColumn], inner: usize) -> String {
    let mut names: Vec<String> = columns
        .iter()
        .map(|found| format!("{:<width$}", found.title, width = found.width))
        .collect();

    names.extend(fields.iter().map(|found| fit(&found.name, found.width)));
    names.push("title".to_owned());

    dim(&fit(&names.join(" "), inner))
}

fn legend(sort: SortMode, bound: &str) -> String {
    let base = format!(
        "j/k move   g/G ends   ␣ stack   v diff   P post   A approve   X dismiss   o web   s sort: {}   x silence   r refresh   q quit",
        sort.label()
    );

    if bound.is_empty() {
        base
    } else {
        format!("{base}   {bound}")
    }
}

fn footer(state: &State<'_>, inner: usize) -> String {
    let message = state.view.message;

    if message.starts_with("error: ") {
        colorize(&fit(message, inner), Color::Red)
    } else if message.is_empty() {
        dim(&fit(&legend(state.sort, state.view.bound), inner))
    } else {
        bold(&fit(message, inner))
    }
}

/// The reviews table as screen rows. `rows` are in cursor order.
#[must_use]
pub fn render(rows: &[PrRow], state: &State<'_>) -> Vec<String> {
    let ui = &state.view;
    let inner = ui.width.saturating_sub(4);
    let columns = columns_for(inner);
    let fields = field_columns(ui.decor, inner.saturating_sub(used(&columns)), MIN_TITLE);
    let frame = Frame {
        inner,
        columns: &columns,
        fields: &fields,
        state: ui,
    };
    let body = ui.height.saturating_sub(CHROME).max(1);
    let busy = if ui.message.starts_with("refreshing") {
        format!("{} ", spinner(ui.now_ms))
    } else {
        String::new()
    };
    let mut out = vec![
        box_top(&format!("{busy}Pull Request Reviews"), ui.width),
        box_row(&head_text(&columns, &fields, inner)),
    ];
    let visible: Vec<Line<Group>> = lines_of(rows)
        .into_iter()
        .skip(ui.offset)
        .take(body)
        .collect();

    for line in &visible {
        match line {
            Line::Header { head, count } => {
                out.push(box_row(&bold(&colorize(
                    &fit(&format!("{} ({count})", head.title()), inner),
                    head.color(),
                ))));
            }
            Line::Row(at) => {
                if let Some(row) = rows.get(*at) {
                    out.push(box_row(&row_text(row, *at == ui.selected, &frame)));
                }
            }
        }
    }

    for at in visible.len()..body {
        out.push(box_row(&if rows.is_empty() && at == 0 {
            dim(&fit(EMPTY, inner))
        } else {
            fit("", inner)
        }));
    }

    let (direct, team) = split(rows);
    let parts = [
        format!("{} {}", prs_in(&direct), Group::Direct.unit()),
        format!("{} {}", prs_in(&team), Group::Team.unit()),
    ];

    out.push(box_row(&footer(state, inner)));
    out.push(box_bottom(
        ui.width,
        &parts.join(" · "),
        if direct.is_empty() {
            Color::Yellow
        } else {
            Color::Cyan
        },
    ));

    out
}
