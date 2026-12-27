//! The rows of one card and the headers between lanes.

use ob_proto::agent::AgentState;
use ob_termtext::{Color, bold, colorize, dim, fit, inverse, strip_control, text_width};
use serde::Deserialize;

use crate::entry::{Badge, BarCell, Entry, Section, Stack};
use ob_state::Group;

use crate::lane::{Lane, lane_of};
use crate::look::{
    Tone, badge_of_statuses, badge_text, ci_rank, gauge_text, group_tone, receipt_text, status_icon,
};
use crate::num::whole;
use crate::text::{
    BadgedRow, MIN_STATUS_COLS, StatusLine, badged_row, bar_text, is_js_space, non_empty,
    state_text, status_for, wrap_text,
};

/// Longest a title may wrap to.
const MAX_TITLE_ROWS: usize = 3;
/// Widest PR chip: three icons and a `+N`.
const CHIP_COLS: usize = 7;
/// Columns of an inline fault's short text.
const FAULT_SHORT_COLS: usize = 24;
/// Columns a tab badge may take inline.
const BADGE_INLINE_COLS: usize = 12;
/// Narrowest cut of a segment worth showing.
const MIN_CUT_COLS: usize = 4;
const SEGMENT_GAP: &str = " · ";
const GROUP_GLYPH: &str = "▸";
const RUNNING_CHECK: &str = "\u{f04e6}";
const WAITING_CHECK: &str = "\u{f051f}";
/// A heavy check's icon takes this colour, running or waiting; the glyph says which.
const HEAVY_CHECK_COLOR: &str = "purple";

/// One tool call of the expanded card.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ToolCall {
    pub label: String,
    pub at: f64,
}

/// The one card shown in full.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Expanded {
    pub tab: String,
    /// None when the calls could not be read.
    #[serde(default)]
    pub tool_calls: Option<Vec<ToolCall>>,
    #[serde(default)]
    pub now: f64,
}

/// How the cards are drawn: compact is one row per card; `expanded` is the one card shown in full.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct CardView {
    /// The clock the card is drawn at (epoch ms).
    #[serde(default)]
    pub now: f64,
    #[serde(default)]
    pub compact: bool,
    #[serde(default)]
    pub expanded: Option<Expanded>,
}

impl CardView {
    fn expands(&self, entry: &Entry) -> bool {
        self.expanded
            .as_ref()
            .is_some_and(|expanded| expanded.tab == entry.tab)
    }

    fn draws_compact(&self, entry: &Entry) -> bool {
        self.compact && entry.section != Section::Orchestration
    }
}

fn spaces(count: usize) -> String {
    " ".repeat(count)
}

fn trim_end(text: &str) -> String {
    text.trim_end_matches(is_js_space).to_owned()
}

fn color_named(name: &str) -> Color {
    Color::from_name(name).unwrap_or(Color::Grey)
}

/// What starts a card's first row: a workspace's digit hint and agent glyph; an orchestration card shows neither.
fn lead_of(entry: &Entry, index: i64) -> String {
    if entry.section == Section::Orchestration {
        return String::new();
    }

    let number = index.saturating_add(1);
    let hint = if index < 9 {
        format!("⌥{number}")
    } else {
        format!("{number:>2}")
    };

    format!("{hint} {} ", entry.glyph)
}

/// The unstyled title rows of an entry: a workspace's digit hint and glyph lead the first, the rest indent under the text.
fn title_rows(entry: &Entry, index: i64, inner: usize, max_rows: usize) -> Vec<String> {
    let lead = lead_of(entry, index);
    let lead_cols = text_width(&lead);
    let lines = wrap_text(&entry.label, inner.saturating_sub(lead_cols).max(1));
    let clipped: Vec<String> = if lines.len() > max_rows {
        let keep = max_rows.saturating_sub(1);
        let mut head: Vec<String> = lines.iter().take(keep).cloned().collect();

        head.push(
            lines
                .iter()
                .skip(keep)
                .cloned()
                .collect::<Vec<_>>()
                .join(" "),
        );
        head
    } else {
        lines
    };

    clipped
        .into_iter()
        .enumerate()
        .map(|(position, line)| {
            if position == 0 {
                format!("{lead}{line}")
            } else {
                format!("{}{line}", spaces(lead_cols))
            }
        })
        .collect()
}

/// What leads a status row: the priority icon under the agent glyph, else blanks as wide as the title's lead.
fn status_indent(entry: &Entry) -> String {
    let width = text_width(&entry.glyph).saturating_add(4);

    non_empty(entry.priority_icon.as_ref()).map_or_else(
        || spaces(width),
        |icon| {
            let lead = format!("   {}", strip_control(icon));
            let pad = width.saturating_sub(text_width(&lead)).max(1);

            format!("{lead}{}", spaces(pad))
        },
    )
}

fn has_problem(entry: &Entry) -> bool {
    non_empty(entry.fault.as_ref()).is_some()
        || non_empty(entry.error.as_ref()).is_some()
        || non_empty(entry.blocked.as_ref()).is_some()
        || entry.marks.unsaved
}

/// Only while the agent works and no fault, cleanup, sweep, unsaved or icebox note has the line.
fn gauge_for(entry: &Entry) -> Option<String> {
    let noted = has_problem(entry) || non_empty(entry.idle_hint.as_ref()).is_some();

    entry
        .gauge
        .filter(|_| entry.state == Some(AgentState::Busy) && !noted)
        .map(gauge_text)
}

/// The claimed PRs as health icons, worst first, for the right edge of the status row.
fn pr_chips(entry: &Entry) -> Option<String> {
    let badge = badge_of_statuses(entry.prs.iter().map(|pr| pr.status.as_str()));

    if badge.icons.is_empty() || entry.badge.is_some() {
        return None;
    }

    Some(badge_text(
        &badge,
        CHIP_COLS,
        entry.at.unwrap_or(0.0),
        entry.at.is_some(),
    ))
}

/// The right edge: the gauge while working, else PR chips unless the bar already shows the one PR.
fn edge_for(entry: &Entry) -> Option<String> {
    gauge_for(entry).or_else(|| {
        if entry.progress.is_some() && entry.prs.len() <= 1 {
            None
        } else {
            pr_chips(entry)
        }
    })
}

fn status_row(text: &str, gauge: Option<&str>, inner: usize) -> String {
    match gauge {
        Some(edge) if inner > text_width(edge).saturating_add(MIN_STATUS_COLS) => {
            format!(
                "{} {edge}",
                fit(
                    text,
                    inner.saturating_sub(text_width(edge)).saturating_sub(1)
                )
            )
        }
        Some(_) | None => fit(text, inner),
    }
}

/// A card's status row, plain for the selected (inverse) card and painted for the others.
struct StatusRows {
    plain: String,
    painted: String,
}

fn paint_part(text: &str, status: Option<&StatusLine>) -> String {
    status.map_or_else(|| text.to_owned(), |line| paint_status(text, line))
}

fn badged_plain(row: &BadgedRow) -> String {
    let badges = if row.badges.is_empty() {
        String::new()
    } else {
        format!(
            " {}",
            row.badges
                .iter()
                .map(|badge| badge.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        )
    };

    format!("{}{badges}{}{}", row.status, row.pad, row.edge)
}

fn badged_painted(row: &BadgedRow, status: Option<&StatusLine>) -> String {
    let badges = if row.badges.is_empty() {
        String::new()
    } else {
        let painted: Vec<String> = row
            .badges
            .iter()
            .map(|badge| {
                badge.color.as_ref().map_or_else(
                    || badge.text.clone(),
                    |name| colorize(&badge.text, color_named(name)),
                )
            })
            .collect();

        format!(" {}", painted.join(" "))
    };
    let edge = if row.edge.is_empty() {
        String::new()
    } else {
        paint_part(&row.edge, status)
    };

    format!(
        "{}{badges}{}{edge}",
        paint_part(&row.status, status),
        row.pad
    )
}

/// The `@perf` panel's icons for the card's checks: the running ones, then the waiting ones, heavy after light in each.
fn check_badges(entry: &Entry) -> Vec<Badge> {
    let Some(checks) = entry.checks else {
        return Vec::new();
    };

    [
        (
            checks.running.saturating_sub(checks.heavy_running),
            RUNNING_CHECK,
            "yellow",
        ),
        (checks.heavy_running, RUNNING_CHECK, HEAVY_CHECK_COLOR),
        (
            checks.waiting.saturating_sub(checks.heavy_waiting),
            WAITING_CHECK,
            "grey",
        ),
        (checks.heavy_waiting, WAITING_CHECK, HEAVY_CHECK_COLOR),
    ]
    .into_iter()
    .filter(|(count, ..)| *count > 0)
    .map(|(count, icon, color)| Badge {
        text: vec![icon; usize::try_from(count).unwrap_or(usize::MAX)].join(" "),
        color: Some(color.to_owned()),
    })
    .collect()
}

/// The status row, with its check icons and decorator badges after the text when it has any.
fn decorated_status(
    entry: &Entry,
    indent: &str,
    status: Option<&StatusLine>,
    edge: Option<&str>,
    inner: usize,
) -> StatusRows {
    let text = format!("{indent}{}", status.map_or("", |line| line.text.as_str()));
    let mut badges = check_badges(entry);

    if let Some(decor) = &entry.decor {
        badges.extend(decor.badges.iter().cloned());
    }

    if badges.is_empty() {
        let plain = status_row(&text, edge, inner);
        let painted = paint_part(&plain, status);

        return StatusRows { plain, painted };
    }

    let row = badged_row(&text, &badges, edge, inner);

    StatusRows {
        plain: badged_plain(&row),
        painted: badged_painted(&row, status),
    }
}

/// Where `part` starts in `line`, in UTF-16 units.
fn start_of(line: &str, part: Option<&str>) -> Option<usize> {
    let wanted = part.filter(|text| !text.is_empty())?;
    let at = line.find(wanted)?;

    line.get(..at).map(|prefix| prefix.encode_utf16().count())
}

/// Time tint and bar cell colours apply only to what is still on the line after fitting.
fn paint_status(line: &str, status: &StatusLine) -> String {
    let chars: Vec<char> = line.chars().collect();
    let tint = status.tint.as_ref();
    let bar = status.bar.as_deref();
    let tint_from = start_of(line, tint.map(|found| found.text.as_str()));
    let glyphs: Vec<char> = bar.map_or_default(bar_text).chars().collect();
    // fitting may have cut the bar, so look for its longest part still on the line
    let bar_from = (0..glyphs.len()).find_map(|cut| {
        let prefix: String = glyphs
            .iter()
            .take(glyphs.len().saturating_sub(cut))
            .collect();

        start_of(line, Some(&prefix))
    });
    let color_at = |index: usize| -> Color {
        let cell = bar
            .zip(bar_from)
            .and_then(|(cells, from)| index.checked_sub(from).and_then(|offset| cells.get(offset)));

        if let Some(found) = cell {
            let here = chars.get(index).map(char::to_string);

            if here.as_deref() == Some(found.glyph.as_str()) {
                return color_named(&found.color);
            }
        }

        let inside = tint.zip(tint_from).filter(|(found, from)| {
            index >= *from && index < from.saturating_add(found.text.chars().count())
        });

        if let Some((found, _)) = inside {
            return found.color;
        }

        status.color
    };
    let colors: Vec<Color> = (0..chars.len()).map(color_at).collect();
    let mut out = String::new();
    let mut run = String::new();
    let mut run_color: Option<Color> = None;

    for (letter, color) in chars.iter().zip(colors.iter()) {
        if run_color.is_some_and(|current| current != *color) {
            if let Some(current) = run_color {
                out.push_str(&colorize(&run, current));
            }
            run.clear();
        }
        run_color = Some(*color);
        run.push(*letter);
    }

    if let Some(current) = run_color {
        out.push_str(&colorize(&run, current));
    }

    out
}

/// Digit, glyph, item id (else the label), then the progress bar when it fits.
fn compact_row(entry: &Entry, index: i64, selected: bool, inner: usize) -> String {
    let head = format!(
        "{}{}",
        lead_of(entry, index),
        entry.item_id.as_ref().unwrap_or(&entry.label)
    );
    let cells = entry
        .progress
        .as_ref()
        .map_or_default(|progress| progress.bar.as_slice());
    let glyphs = bar_text(cells);
    let used = text_width(&head)
        .saturating_add(1)
        .saturating_add(text_width(&glyphs));
    let faded = |row: String| if entry.stale { dim(&row) } else { row };

    if cells.is_empty() || used > inner {
        return if selected {
            inverse(&fit(&head, inner))
        } else {
            faded(fit(&head, inner))
        };
    }

    if selected {
        return inverse(&fit(&format!("{head} {glyphs}"), inner));
    }

    let bar: String = cells
        .iter()
        .map(|cell| colorize(&cell.glyph, color_named(&cell.color)))
        .collect();

    faded(format!(
        "{head} {bar}{}",
        spaces(inner.saturating_sub(used))
    ))
}

struct Segment {
    text: String,
    color: Color,
    cells: Option<Vec<BarCell>>,
}

impl Segment {
    fn painted(&self) -> String {
        self.cells.as_ref().map_or_else(
            || colorize(&self.text, self.color),
            |cells| {
                let mut line = StatusLine::colored(&self.text, self.color);
                line.bar = Some(cells.clone());

                paint_status(&self.text, &line)
            },
        )
    }
}

fn short_fault(fault: &str) -> String {
    let first = fault
        .split('\n')
        .next()
        .unwrap_or("")
        .trim_matches(is_js_space);

    trim_end(&fit(&format!("✗ {first}"), FAULT_SHORT_COLS))
}

/// The counters of the Orchestrator's card: `2 watching · 3 need you (2 plan, 1 CI)`; none when both are zero.
fn counts_text(counts: &crate::entry::Counts) -> Option<String> {
    let kinds = counts
        .kinds
        .iter()
        .map(|(kind, amount)| format!("{amount} {kind}"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut parts: Vec<String> = Vec::new();

    if counts.watching > 0 {
        parts.push(format!("{} watching", counts.watching));
    }

    if counts.needs_you > 0 {
        parts.push(format!("{} need you ({kinds})", counts.needs_you));
    }

    (!parts.is_empty()).then(|| parts.join(SEGMENT_GAP))
}

/// Highest priority first: fault, agent state and elapsed time, tab badge, counters, last turn.
fn inline_segments(entry: &Entry, now: f64) -> Vec<Segment> {
    if let Some(fault) = non_empty(entry.fault.as_ref()) {
        return vec![Segment {
            text: short_fault(fault),
            color: Color::Red,
            cells: None,
        }];
    }

    let mut segments = Vec::new();

    if entry.state.is_some() {
        let status = state_text(entry, now);
        let plain = status.plain_text();

        if !plain.is_empty() {
            segments.push(Segment {
                text: plain,
                color: status.color,
                cells: None,
            });
        }
    }

    if let Some(badge) = &entry.badge {
        segments.push(Segment {
            text: badge_text(
                badge,
                BADGE_INLINE_COLS,
                badge.at.unwrap_or(0.0),
                badge.at.is_some(),
            ),
            color: badge.color(),
            cells: badge.cells(),
        });
    }

    if let Some(text) = entry.counts.as_ref().and_then(counts_text) {
        segments.push(Segment {
            text,
            color: Color::Cyan,
            cells: None,
        });
    }

    if let Some(receipt) = entry
        .receipt
        .as_ref()
        .filter(|_| entry.state != Some(AgentState::Busy))
    {
        segments.push(Segment {
            text: receipt_text(receipt),
            color: Color::Grey,
            cells: None,
        });
    }

    segments
}

/// The segments that fit `room` columns, in priority order; one that does not fit is skipped. Only the first is ever cut to fit.
fn fit_segments(segments: Vec<Segment>, room: usize) -> Vec<Segment> {
    let mut kept: Vec<Segment> = Vec::new();
    let mut used = 0_usize;

    for segment in segments {
        let gap = if kept.is_empty() {
            0
        } else {
            text_width(SEGMENT_GAP)
        };
        let total = used
            .saturating_add(gap)
            .saturating_add(text_width(&segment.text));

        if total <= room {
            used = total;
            kept.push(segment);
            continue;
        }

        if kept.is_empty() && room >= MIN_CUT_COLS {
            kept.push(Segment {
                text: trim_end(&fit(&segment.text, room)),
                color: segment.color,
                cells: segment.cells,
            });
            break;
        }
    }

    kept
}

/// The one row of an orchestration card: the name, then its inline status in the state's colours.
fn one_line(entry: &Entry, selected: bool, inner: usize, now: f64) -> String {
    let name = trim_end(&fit(&entry.label, inner));
    let head = format!("{name}  ");
    let room = inner.saturating_sub(text_width(&head));
    let roomy = inner > text_width(&head) && text_width(&entry.label) < inner;
    let kept = if roomy {
        fit_segments(inline_segments(entry, now), room)
    } else {
        Vec::new()
    };
    let joined = kept
        .iter()
        .map(|segment| segment.text.as_str())
        .collect::<Vec<_>>()
        .join(SEGMENT_GAP);

    if selected {
        return inverse(&fit(
            &if kept.is_empty() {
                name
            } else {
                format!("{head}{joined}")
            },
            inner,
        ));
    }

    if kept.is_empty() {
        return fit(&name, inner);
    }

    let detail = kept
        .iter()
        .map(Segment::painted)
        .collect::<Vec<_>>()
        .join(SEGMENT_GAP);

    format!(
        "{head}{detail}{}",
        spaces(room.saturating_sub(text_width(&joined)))
    )
}

/// `stack 12·[13]·14`: the claimed layer in brackets, layers in order bottom to top.
fn stack_text(stack: &Stack) -> String {
    let layers: Vec<String> = stack
        .prs
        .iter()
        .map(|number| {
            let name = if *number == stack.current {
                format!("[{number}]")
            } else {
                number.to_string()
            };
            let reached = stack
                .reached
                .get(&number.to_string())
                .map_or("", String::as_str);

            format!("{name}{reached}")
        })
        .collect();

    format!("stack {}", layers.join("·"))
}

fn ago(millis: f64) -> String {
    let secs = whole((millis / 1000.0).round());

    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m", secs / 60)
    } else {
        format!("{}h", secs / 3600)
    }
}

/// The CI row of an expanded card: the worst state across its PRs; none when no PR has a CI state.
fn ci_row(entry: &Entry) -> Option<String> {
    let mut worst: Option<(u8, &str)> = None;

    for found in entry.prs.iter().filter_map(|pr| ci_rank(&pr.status)) {
        if worst.is_none_or(|(rank, _)| found.0 > rank) {
            worst = Some(found);
        }
    }

    worst.map(|(_, text)| format!("CI {text}"))
}

/// The PR and CI rows of an expanded card: one per PR, then the worst CI state, then the last tool calls.
fn detail_rows(entry: &Entry, tool_calls: &[ToolCall], now: f64) -> Vec<String> {
    let mut rows: Vec<String> = entry
        .prs
        .iter()
        .map(|pr| {
            let icon =
                status_icon(&pr.status).map_or_else(String::new, |glyph| format!(" {glyph}"));

            format!("PR #{} · {}{icon}", pr.number, pr.status)
        })
        .collect();

    if rows.is_empty() {
        rows.push("No PR yet".to_owned());
    }

    rows.extend(ci_row(entry));

    if tool_calls.is_empty() {
        rows.push("No tool calls yet".to_owned());
    } else {
        rows.push("Recent tool calls".to_owned());
        rows.extend(
            tool_calls
                .iter()
                .map(|call| format!("  {} {}", call.label, ago(now - call.at))),
        );
    }

    rows
}

/// The expanded card: the whole title, the state, the PR and CI rows and the last tool calls.
fn expanded_lines(
    entry: &Entry,
    index: i64,
    selected: bool,
    inner: usize,
    view: &CardView,
) -> Vec<String> {
    let now = view.now;
    let tool_calls = view
        .expanded
        .as_ref()
        .and_then(|expanded| expanded.tool_calls.as_deref())
        .unwrap_or_default();
    let detail_now = view.expanded.as_ref().map_or(0.0, |expanded| expanded.now);
    let indent = status_indent(entry);
    let status = status_for(entry, now);
    let titles = title_rows(entry, index, inner, usize::MAX)
        .into_iter()
        .map(|row| fit(&row, inner));
    let has_badges = entry.checks.is_some()
        || entry
            .decor
            .as_ref()
            .is_some_and(|decor| !decor.badges.is_empty());
    let row = (status.is_some() || has_badges)
        .then(|| decorated_status(entry, &indent, status.as_ref(), None, inner));
    let pad = spaces(text_width(&indent));
    let details = detail_rows(entry, tool_calls, detail_now)
        .into_iter()
        .map(|text| fit(&format!("{pad}{text}"), inner));
    let middle = row.map(|rows| if selected { rows.plain } else { rows.painted });
    let all: Vec<String> = titles.chain(middle).chain(details).collect();

    if selected {
        all.iter().map(|line| inverse(line)).collect()
    } else {
        all
    }
}

/// Screen rows one entry takes: its wrapped title, a status line, its stack lines and receipt; a compact card is one row.
#[must_use]
pub fn entry_height(entry: &Entry, index: i64, inner: usize, view: &CardView) -> usize {
    if entry.section == Section::Orchestration {
        return 1;
    }

    if view.expands(entry) {
        return expanded_lines(entry, index, false, inner, view).len();
    }

    if view.draws_compact(entry) {
        return 1;
    }

    title_rows(entry, index, inner, MAX_TITLE_ROWS)
        .len()
        .saturating_add(1)
        .saturating_add(entry.stacks.len())
        .saturating_add(usize::from(entry.receipt.is_some()))
}

/// Each row is `inner` columns: the current card inverse, others with a coloured status line.
#[must_use]
pub fn entry_lines(
    entry: &Entry,
    index: i64,
    selected: bool,
    inner: usize,
    view: &CardView,
) -> Vec<String> {
    let now = view.now;
    if entry.section == Section::Orchestration {
        return vec![one_line(entry, selected, inner, now)];
    }

    if view.expands(entry) {
        return expanded_lines(entry, index, selected, inner, view);
    }

    if view.draws_compact(entry) {
        return vec![compact_row(entry, index, selected, inner)];
    }

    let titles: Vec<String> = title_rows(entry, index, inner, MAX_TITLE_ROWS)
        .iter()
        .map(|row| fit(row, inner))
        .collect();
    let indent = status_indent(entry);
    let status = entry.badge.as_ref().map_or_else(
        || status_for(entry, now),
        |badge| {
            let mut line = StatusLine::colored(
                &badge_text(
                    badge,
                    inner.saturating_sub(text_width(&indent)).max(1),
                    badge.at.unwrap_or(0.0),
                    badge.at.is_some(),
                ),
                badge.color(),
            );
            line.bar = badge.cells();

            Some(line)
        },
    );
    let edge = edge_for(entry);
    let row = decorated_status(entry, &indent, status.as_ref(), edge.as_deref(), inner);
    let pad = spaces(text_width(&indent));
    let stacks: Vec<String> = entry
        .stacks
        .iter()
        .map(|stack| fit(&format!("{pad}{}", stack_text(stack)), inner))
        .collect();
    let receipt: Vec<String> = entry
        .receipt
        .iter()
        .map(|found| fit(&format!("{pad}{}", receipt_text(found)), inner))
        .collect();

    if selected {
        return titles
            .iter()
            .chain(std::iter::once(&row.plain))
            .chain(stacks.iter())
            .chain(receipt.iter())
            .map(|line| inverse(line))
            .collect();
    }

    let lines: Vec<String> = titles
        .iter()
        .cloned()
        .chain(std::iter::once(row.painted))
        .chain(stacks.iter().map(|line| dim(line)))
        .chain(receipt.iter().map(|line| dim(line)))
        .collect();

    if entry.stale {
        lines.iter().map(|line| dim(line)).collect()
    } else {
        lines
    }
}

/// What heads an entry: its decorator group while the sidebar groups by one, else its lane; an orchestration tab has none.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Heading {
    Group(String),
    Lane(Lane),
}

fn heading_of(entry: &Entry) -> Option<Heading> {
    if entry.section == Section::Orchestration {
        return None;
    }

    entry.group.as_ref().map_or_else(
        || lane_of(entry).map(Heading::Lane),
        |group| Some(Heading::Group(group.clone())),
    )
}

/// Whether entry `index` is the first of its lane (or decorator group), which the header row sits above.
#[must_use]
pub fn starts_lane(list: &[Entry], index: usize) -> bool {
    let Some(current) = list.get(index).and_then(heading_of) else {
        return false;
    };

    index == 0
        || list
            .get(index.saturating_sub(1))
            .and_then(heading_of)
            .as_ref()
            != Some(&current)
}

const fn lane_glyph(lane: Lane) -> &'static str {
    match lane {
        Lane::Group(group) => match group {
            Group::BurningTokens => "\u{f0493}",
            Group::WaitingOnChecks | Group::WaitingOnCi | Group::WaitingOnOthers => "\u{f051f}",
            Group::Idle => "■",
            Group::Done => "◇",
            Group::Iceboxed => "\u{f06d0}",
            Group::CommentProposals
            | Group::WaitingForInput
            | Group::PlanToApprove
            | Group::Requests
            | Group::Stuck
            | Group::ReviewReady
            | Group::CiFailing
            | Group::Conflict
            | Group::ChangesRequested => "\u{f0e47}",
        },
        Lane::Reviews => "◎",
    }
}

/// A header row: a dim rule with the glyph and the capitalised name in `tone`.
pub(crate) fn group_header(glyph: &str, name: &str, tone: Tone, inner: usize) -> String {
    let mut letters = name.chars();
    let shown: String = letters
        .next()
        .map_or_default(|first| first.to_uppercase().chain(letters).collect());
    let title = format!("{glyph} {shown}");
    let rule = "─".repeat(inner.saturating_sub(text_width(&title).saturating_add(4)));
    let line = fit(&format!("── {title} {rule}"), inner);

    if tone == Tone::Dim {
        return dim(&line);
    }

    // only the name takes the tone; the rule either side of it stays dim
    match (line.split_once(&title), line.strip_prefix("── ")) {
        (Some((before, after)), _) => {
            format!("{}{}{}", dim(before), paint(&title, tone), dim(after))
        }
        // a narrow pane cut the name: what is left of it keeps the tone
        (None, Some(cut)) => format!("{}{}", dim("── "), paint(cut, tone)),
        (None, None) => dim(&line),
    }
}

fn paint(text: &str, tone: Tone) -> String {
    match tone {
        Tone::Dim => dim(text),
        Tone::Color(color) => colorize(text, color),
        Tone::Bold(color) => bold(&colorize(text, color)),
    }
}

/// The tone of a lane's header: its group's; the reviews lane has none.
const fn lane_tone(lane: Lane) -> Tone {
    match lane {
        Lane::Group(group) => group_tone(group),
        Lane::Reviews => Tone::Dim,
    }
}

/// The header row above the first card of `entry`'s heading: its decorator group, else its lane.
#[must_use]
pub fn header_for(entry: &Entry, inner: usize) -> String {
    entry.group.as_ref().map_or_else(
        || {
            lane_of(entry).map_or_default(|lane| {
                group_header(lane_glyph(lane), lane.label(), lane_tone(lane), inner)
            })
        },
        |group| group_header(GROUP_GLYPH, group, Tone::Dim, inner),
    )
}

/// The header row of the heading that starts at `list[index]`, with how many cards sit under it.
#[must_use]
pub fn header_at(list: &[Entry], index: usize, inner: usize) -> String {
    let Some(entry) = list.get(index) else {
        return String::new();
    };
    let heading = heading_of(entry);
    let count = list
        .iter()
        .filter(|other| heading_of(other) == heading)
        .count()
        .saturating_add(entry.folded);
    let (glyph, name, tone) = match &heading {
        Some(Heading::Group(group)) => (GROUP_GLYPH, group.as_str(), Tone::Dim),
        Some(Heading::Lane(lane)) => (lane_glyph(*lane), lane.label(), lane_tone(*lane)),
        None => return String::new(),
    };

    let fold = if entry.folded > 0 { " ▸" } else { "" };

    group_header(glyph, &format!("{name} ({count}){fold}"), tone, inner)
}

/// Row heights for the whole list in a pane `width` columns wide; the first entry of each lane carries its header.
#[must_use]
pub fn entry_heights(list: &[Entry], width: usize, view: &CardView) -> Vec<usize> {
    let pinned = crate::scroll::pinned_count(list);
    let pinned_rows = i64::try_from(pinned).unwrap_or(0);

    list.iter()
        .enumerate()
        .map(|(position, entry)| {
            let index = i64::try_from(position)
                .unwrap_or(0)
                .saturating_sub(pinned_rows);
            let height = entry_height(entry, index, width.saturating_sub(4).max(1), view);

            height.saturating_add(usize::from(starts_lane(list, position)))
        })
        .collect()
}
