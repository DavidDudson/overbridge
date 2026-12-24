//! The human view: the prompts a person sent the agents, with their lengths and the involvement summary (`src/perf-human.ts`).

use ob_history::num::{js_str, round_js, to_f64};
use ob_table::{Cell, Column, Kind, SortState, mark_cell, sort_rows, sort_title};
use ob_termtext::{Color, bold, box_bottom, box_row, box_top, dim, fit, plural};
use serde::Deserialize;

use crate::frame::{ListCursor, VIEW_CHROME, ViewFrame, filler_rows, selectable_rows};
use crate::text::{pad_end, pad_start};

/// Rows the human view's frame uses besides its body: a denials-style frame plus the distribution line.
const HUMAN_CHROME: usize = VIEW_CHROME + 1;

const LEGEND: &str = "j/k move   g/G ends   </> column   / search   v view   S asc/desc   r reload   q quit   w window";

const BUCKET_LABELS: [&str; 5] = ["≤20", "≤100", "≤500", "≤2000", ">2000"];
const BUCKET_LIMITS: [i64; 4] = [20, 100, 500, 2000];

const MS_PER_MINUTE: i64 = 60_000;
const MINUTES_PER_DAY: i64 = 1440;

/// One prompt a person sent, as the store keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct HumanInput {
    /// Epoch ms.
    pub at: i64,
    pub ws: String,
    /// The prompt's whole length; `text` may be cut.
    pub chars: i64,
    pub text: String,
    /// Epoch ms the workspace's work merged.
    pub merged: Option<i64>,
}

/// Human involvement over the window: prompts, their lengths, and the questions put to the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct HumanStats {
    pub prompts: i64,
    /// Prompts the watch or another automation typed.
    #[serde(default)]
    pub auto: i64,
    pub measured: i64,
    pub chars: i64,
    #[serde(rename = "maxChars")]
    pub max_chars: i64,
    /// Measured prompts per length bucket.
    #[serde(default)]
    pub buckets: [i64; 5],
    #[serde(rename = "questionsAsked")]
    pub questions_asked: i64,
    #[serde(rename = "questionsAnswered")]
    pub questions_answered: i64,
    #[serde(rename = "questionsDeclined")]
    pub questions_declined: i64,
    #[serde(rename = "permissionsAsked")]
    pub permissions_asked: i64,
    #[serde(rename = "permissionsAnswered")]
    pub permissions_answered: i64,
    #[serde(rename = "permissionsDeclined")]
    pub permissions_declined: i64,
}

/// What the human view shows besides its rows: the search box, the involvement stats and the local time zone.
#[derive(Debug, Clone, Copy)]
pub struct HumanScreen<'a> {
    pub query: &'a str,
    pub searching: bool,
    pub stats: &'a HumanStats,
    /// Minutes east of UTC the stamps are drawn in.
    pub offset_minutes: i64,
}

/// The human view's columns: when it was sent, where, how long, and what it said.
pub const HUMAN_COLUMNS: [Column<HumanInput>; 5] = [
    Column {
        id: "when",
        label: "when",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.at)),
    },
    Column {
        id: "ws",
        label: "ws",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.ws.clone())),
    },
    Column {
        id: "merged",
        label: "merged",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| row.merged.map(Cell::Number),
    },
    Column {
        id: "chars",
        label: "chars",
        kind: Kind::Number,
        starts_asc: false,
        value: |row| Some(Cell::Number(row.chars)),
    },
    Column {
        id: "text",
        label: "text",
        kind: Kind::Text,
        starts_asc: false,
        value: |row| Some(Cell::Text(row.text.clone())),
    },
];

/// The columns `s` steps through, in order.
pub const HUMAN_PRESETS: [&str; 4] = ["when", "merged", "chars", "ws"];

/// The sort the view starts in: newest first.
pub const HUMAN_DEFAULT: SortState = SortState {
    column: "when",
    desc: true,
};

/// The rows whose text or workspace contains `query` (case-insensitive), ordered by `sort` (newest first when none).
#[must_use]
pub fn list_human(rows: &[HumanInput], query: &str, sort: Option<SortState>) -> Vec<HumanInput> {
    let needle = query.trim().to_lowercase();
    let found: Vec<HumanInput> = rows
        .iter()
        .filter(|row| {
            needle.is_empty()
                || row.text.to_lowercase().contains(&needle)
                || row.ws.to_lowercase().contains(&needle)
        })
        .cloned()
        .collect();

    sort_rows(&found, &HUMAN_COLUMNS, sort.or(Some(HUMAN_DEFAULT)))
}

/// The date of day number `days` since 1970-01-01, as (month, day).
const fn month_day(days: i64) -> (i64, i64) {
    let shifted = days.saturating_add(719_468);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era = day_of_era
        .saturating_sub(day_of_era.div_euclid(1460))
        .saturating_add(day_of_era.div_euclid(36_524))
        .saturating_sub(day_of_era.div_euclid(146_096))
        .div_euclid(365);
    let day_of_year = day_of_era.saturating_sub(
        year_of_era
            .saturating_mul(365)
            .saturating_add(year_of_era.div_euclid(4))
            .saturating_sub(year_of_era.div_euclid(100)),
    );
    let shifted_month = day_of_year
        .saturating_mul(5)
        .saturating_add(2)
        .div_euclid(153);
    let day = day_of_year
        .saturating_sub(
            shifted_month
                .saturating_mul(153)
                .saturating_add(2)
                .div_euclid(5),
        )
        .saturating_add(1);
    let month = if shifted_month < 10 {
        shifted_month.saturating_add(3)
    } else {
        shifted_month.saturating_sub(9)
    };

    (month, day)
}

/// `MM-DD HH:MM` in the local time `offset_minutes` east of UTC.
fn stamp(at: i64, offset_minutes: i64) -> String {
    let minutes = at.div_euclid(MS_PER_MINUTE).saturating_add(offset_minutes);
    let (month, day) = month_day(minutes.div_euclid(MINUTES_PER_DAY));
    let of_day = minutes.rem_euclid(MINUTES_PER_DAY);

    format!(
        "{month:02}-{day:02} {:02}:{:02}",
        of_day.div_euclid(60),
        of_day.rem_euclid(60)
    )
}

const fn is_blank(letter: char) -> bool {
    letter <= ' ' || (letter >= '\u{7f}' && letter <= '\u{9f}')
}

/// One line of a prompt: line breaks and runs of spaces become single spaces.
fn one_line(text: &str) -> String {
    let mut out = String::new();
    let mut gap = false;

    for letter in text.chars() {
        if is_blank(letter) {
            gap = true;
        } else {
            if gap {
                out.push(' ');
            }

            gap = false;
            out.push(letter);
        }
    }

    out.trim_matches(|letter: char| letter.is_whitespace() || letter == '\u{feff}')
        .to_owned()
}

fn units(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// UTF-16 units `from..to` of `text` (the way `slice` counts).
fn slice_units(text: &str, from: usize, to: usize) -> String {
    let all: Vec<u16> = text.encode_utf16().collect();

    String::from_utf16_lossy(all.get(from..to.min(all.len())).unwrap_or_default())
}

/// `text` cut into lines of at most `width` units, at most `max` of them (the last ends in an ellipsis when cut).
fn wrap(text: &str, width: usize, max: usize) -> Vec<String> {
    let flat = one_line(text);
    let total = units(&flat);
    let mut out: Vec<String> = Vec::new();
    let mut at = 0_usize;

    while at < total && out.len() < max {
        out.push(slice_units(&flat, at, at.saturating_add(width)));
        at = at.saturating_add(width);
    }

    if out.len() == max
        && total > width.saturating_mul(max)
        && let Some(last) = out.last_mut()
    {
        *last = format!("{}…", slice_units(last, 0, width.saturating_sub(1)));
    }

    out
}

const fn unanswered(asked: i64, answered: i64, declined: i64) -> i64 {
    let open = asked.saturating_sub(answered).saturating_sub(declined);

    if open < 0 { 0 } else { open }
}

/// The involvement summary line shown under the list.
fn human_footer(stats: &HumanStats) -> String {
    let asked = stats
        .questions_asked
        .saturating_add(stats.permissions_asked);
    let answered = stats
        .questions_answered
        .saturating_add(stats.permissions_answered);
    let open = unanswered(
        stats.questions_asked,
        stats.questions_answered,
        stats.questions_declined,
    )
    .saturating_add(unanswered(
        stats.permissions_asked,
        stats.permissions_answered,
        stats.permissions_declined,
    ));
    let lengths = if stats.measured > 0 {
        format!(
            " · mean {} max {} chars",
            js_str(mean_chars(stats).unwrap_or_default()),
            stats.max_chars
        )
    } else {
        String::new()
    };

    format!(
        "prompts {}{lengths} · asked {asked}, answered {answered}, unanswered {open}",
        stats.prompts
    )
}

/// The mean length of a measured prompt, to the nearest character.
pub(crate) fn mean_chars(stats: &HumanStats) -> Option<f64> {
    (stats.measured > 0).then(|| round_js(to_f64(stats.chars) / to_f64(stats.measured)))
}

/// The involvement lines of a summary, or none when there was none.
pub(crate) fn human_lines(stats: &HumanStats) -> Vec<String> {
    if stats.prompts == 0 && stats.questions_asked == 0 && stats.permissions_asked == 0 {
        return Vec::new();
    }

    let counted =
        |count: i64, word: &str| format!("{count} {word}{}", if count == 1 { "" } else { "s" });
    let automated = if stats.auto == 0 {
        String::new()
    } else {
        format!(" (+{} automated)", stats.auto)
    };
    let lengths = if stats.measured > 0 {
        format!(
            ", {} chars, mean {}, longest {}",
            stats.chars,
            js_str(mean_chars(stats).unwrap_or_default()),
            stats.max_chars
        )
    } else {
        String::new()
    };
    let mut lines = vec![format!(
        "human    {}{automated}{lengths}",
        counted(stats.prompts, "prompt")
    )];

    if stats.measured > 0 {
        let buckets: Vec<String> = BUCKET_LABELS
            .iter()
            .zip(stats.buckets)
            .map(|(label, count)| format!("{label} {count}"))
            .collect();

        lines.push(format!("lengths  {}", buckets.join("  ")));
    }

    lines.push(format!(
        "asked    questions {} ({} answered, {} declined)  permissions {} ({} allowed, {} declined)",
        stats.questions_asked,
        stats.questions_answered,
        stats.questions_declined,
        stats.permissions_asked,
        stats.permissions_answered,
        stats.permissions_declined
    ));

    lines
}

/// The lengths of the listed prompts as bucket counts, for the distribution line.
fn length_buckets(rows: &[HumanInput]) -> String {
    let mut counts = [0_usize; 5];

    for row in rows {
        let at = BUCKET_LIMITS
            .iter()
            .position(|limit| row.chars <= *limit)
            .unwrap_or(BUCKET_LIMITS.len());

        if let Some(slot) = counts.get_mut(at) {
            *slot = slot.saturating_add(1);
        }
    }

    BUCKET_LABELS
        .iter()
        .zip(counts)
        .map(|(label, count)| format!("{label} {count}"))
        .collect::<Vec<_>>()
        .join("  ")
}

fn header_line(sort: Option<SortState>) -> String {
    let cell = |label: &str, padded: String, id: &str| mark_cell(&padded, label, sort, id, false);

    format!(
        "{} {} {} {}  {}",
        cell("when", pad_end("when", 11), "when"),
        cell("ws", pad_end("ws", 18), "ws"),
        cell("merged", pad_end("merged", 11), "merged"),
        cell("chars", pad_start("chars", 6), "chars"),
        cell("text", "text".to_owned(), "text"),
    )
}

fn row_text(row: &HumanInput, text_width: usize, offset_minutes: i64) -> String {
    let merged = row
        .merged
        .map_or_else(|| "-".to_owned(), |at| stamp(at, offset_minutes));

    format!(
        "{} {} {} {}  {}",
        pad_end(&stamp(row.at, offset_minutes), 11),
        pad_end(&row.ws.chars().take(18).collect::<String>(), 18),
        pad_end(&merged, 11),
        pad_start(&row.chars.to_string(), 6),
        one_line(&row.text)
            .chars()
            .take(text_width)
            .collect::<String>()
    )
}

fn preview_rows(picked: Option<&HumanInput>, inner: usize) -> Vec<String> {
    let lines = picked.map_or_else(Vec::new, |row| wrap(&row.text, inner.saturating_sub(8), 3));

    (0..3)
        .map(|index| {
            box_row(&fit(
                &lines.get(index).map_or_else(String::new, |line| {
                    format!("{}{line}", if index == 0 { "text    " } else { "        " })
                }),
                inner,
            ))
        })
        .collect()
}

/// The human wordings view as screen rows: one row per prompt; the selected one's full text (cut to three lines) shows below.
/// `offset_minutes` is the local time zone, east of UTC, the stamps are drawn in.
#[must_use]
pub fn render_human(
    list: &[HumanInput],
    cursor: ListCursor,
    frame: &ViewFrame<'_>,
    search: HumanScreen<'_>,
) -> Vec<String> {
    let inner = frame.width.saturating_sub(4);
    let body = frame.height.saturating_sub(HUMAN_CHROME).max(1);
    let titled = sort_title(frame.sort, &HUMAN_COLUMNS);
    let order = if titled.is_empty() {
        "default order"
    } else {
        &titled
    };
    let note = if search.searching {
        format!(" · search: {}▏", search.query)
    } else if search.query.is_empty() {
        String::new()
    } else {
        format!(" · search: {}", search.query)
    };
    let legend = format!(
        "{LEGEND}{}",
        if search.searching {
            "   enter keep · esc clear"
        } else {
            ""
        }
    );
    let text_width = inner.saturating_sub(48).max(10);
    let lines: Vec<String> = list
        .iter()
        .skip(cursor.offset)
        .take(body)
        .map(|row| row_text(row, text_width, search.offset_minutes))
        .collect();
    let empty = if search.query.is_empty() {
        "no input yet: what you type to an agent is kept here, on this machine only".to_owned()
    } else {
        format!("nothing matches \"{}\"", search.query)
    };
    let mut rows = vec![
        box_top(
            &format!("Human input · {} · {order}{note}", frame.window_label),
            frame.width,
        ),
        box_row(&dim(&fit(&header_line(frame.sort), inner))),
    ];

    rows.extend(selectable_rows(&lines, cursor, inner));
    rows.extend(filler_rows(
        lines.len(),
        body,
        inner,
        list.is_empty().then_some(empty.as_str()),
    ));
    rows.extend(preview_rows(list.get(cursor.selected), inner));
    rows.push(box_row(&fit(
        &format!("{}   {}", length_buckets(list), human_footer(search.stats)),
        inner,
    )));
    rows.push(box_row(&if frame.message.is_empty() {
        dim(&fit(&legend, inner))
    } else {
        bold(&fit(frame.message, inner))
    }));
    rows.push(box_bottom(
        frame.width,
        &plural(list.len(), "prompt"),
        Color::Yellow,
    ));

    rows
}
