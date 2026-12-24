//! The words of a card: durations, wrapping, the agent's status line and the row that carries decorator badges
//! (`durationText`, `wrapText`, `stateText`, `statusFor` and `badgedRow` of `src/sidebar.ts`).

use ob_proto::agent::AgentState;
use ob_proto::gui::StateCard;
use ob_state::check_name;
use ob_termtext::{Color, fit, plural, strip_control, text_width};

use crate::entry::{Badge, BarCell, Entry, Finish, Progress, Section};
use crate::lane::is_resting;
use crate::num::whole;

/// The key that opens the review of a card's proposals.
const REVIEW_KEY: &str = "R";
/// Narrowest text a status row keeps when a gauge shares it.
pub(crate) const MIN_STATUS_COLS: usize = 8;
/// Narrowest cut of the badges (`MIN_BADGE_COLS`).
const MIN_BADGE_COLS: usize = 6;
const MINUTE_MS: f64 = 60_000.0;

/// The elapsed time of a status line in its own colour.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tint {
    pub text: String,
    pub color: Color,
}

/// A status line: its words and their colour. `time` is kept apart because it sits after the bar and before the words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    pub text: String,
    pub color: Color,
    pub time: Option<String>,
    pub tint: Option<Tint>,
    pub bar: Option<Vec<BarCell>>,
}

impl StatusLine {
    /// A line of one colour and no time, tint or bar.
    #[must_use]
    pub fn colored(text: &str, color: Color) -> Self {
        Self::plain(text, color)
    }

    fn plain(text: &str, color: Color) -> Self {
        Self {
            text: text.to_owned(),
            color,
            time: None,
            tint: None,
            bar: None,
        }
    }

    /// The line as plain text: its time, then its words.
    #[must_use]
    pub fn plain_text(&self) -> String {
        join_filled(
            [self.time.as_deref().unwrap_or(""), self.text.as_str()],
            " ",
        )
    }
}

/// The glyphs of a bar without colour (`barText`).
#[must_use]
pub fn bar_text(cells: &[BarCell]) -> String {
    cells.iter().map(|cell| cell.glyph.as_str()).collect()
}

fn join_filled<'a>(parts: impl IntoIterator<Item = &'a str>, separator: &str) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

pub(crate) fn non_empty(text: Option<&String>) -> Option<&str> {
    text.map(String::as_str).filter(|value| !value.is_empty())
}

/// `4m12s` under ten minutes, then `12m`, then `1h05m`; `seconds: false` rounds down to whole minutes (under a minute stays in seconds).
#[must_use]
pub fn duration_text(millis: f64, seconds: bool) -> String {
    let secs = whole(millis / 1000.0);

    if secs < 60 {
        return format!("{secs}s");
    }

    let mins = secs / 60;

    if mins < 10 {
        return if seconds {
            format!("{mins}m{:02}s", secs % 60)
        } else {
            format!("{mins}m")
        };
    }

    if mins < 60 {
        format!("{mins}m")
    } else {
        format!("{}h{:02}m", mins / 60, mins % 60)
    }
}

/// The colour of the elapsed time of a card in `state` after `millis`; none keeps the status line's own colour.
fn time_tint(state: &AgentState, millis: f64) -> Option<Color> {
    let steps: Vec<(f64, Color)> = match state {
        AgentState::Busy => vec![
            (10.0 * MINUTE_MS, Color::Yellow),
            (30.0 * MINUTE_MS, Color::Red),
        ],
        AgentState::Waiting => vec![(0.0, Color::Yellow), (10.0 * MINUTE_MS, Color::Red)],
        AgentState::Bg => vec![(30.0 * MINUTE_MS, Color::Yellow)],
        AgentState::Done => vec![(60.0 * MINUTE_MS, Color::Grey)],
        AgentState::Empty | AgentState::Idle | AgentState::End | AgentState::Unrecognized(_) => {
            Vec::new()
        }
    };

    steps
        .iter()
        .rev()
        .find(|(from, _)| millis >= *from)
        .map(|(_, color)| *color)
}

const fn base_text(state: &AgentState) -> (&'static str, Color) {
    match state {
        AgentState::Waiting => ("needs input", Color::Yellow),
        AgentState::Empty => ("empty", Color::Grey),
        AgentState::Done => ("finished", Color::Green),
        AgentState::Bg => ("background tasks", Color::Cyan),
        AgentState::Busy => ("burning tokens", Color::Blue),
        AgentState::Idle => ("idle", Color::Grey),
        AgentState::End => ("ended", Color::Red),
        AgentState::Unrecognized(_) => ("", Color::Grey),
    }
}

/// The section and step the status line names for a stage (`SECTION_STEP`).
fn section_step(stage: &str) -> Option<(&'static str, &'static str)> {
    Some(match stage {
        "plan" => ("plan", "design"),
        "implement" => ("implement", "code"),
        "check" => ("check", "run"),
        "check-fix" => ("check", "fix"),
        "mob-review" => ("review", "panel"),
        "review-fix" => ("review", "fix"),
        "pr" => ("pr", "open"),
        "ci" => ("ci", "run"),
        "ci-fix" => ("ci", "fix"),
        "ai-review" => ("ai", "review"),
        "ai-fix" => ("ai", "fix"),
        "human-review" => ("human", "review"),
        "human-fix" => ("human", "fix"),
        "sync-main" => ("land", "sync"),
        "mergeable" => ("land", "ready"),
        "merged" => ("land", "merged"),
        _ => return None,
    })
}

fn stage_of(progress: &Progress) -> Option<(&'static str, &'static str)> {
    section_step(if progress.mergeable {
        "mergeable"
    } else {
        progress.current.as_str()
    })
}

/// What a working card says it is doing: `goal:step:action`, the goal standing in for the stage's section while there is one.
fn busy_text(entry: &Entry) -> String {
    if let Some(name) = check_name(entry.action.as_deref()) {
        return join_filled(["waiting on checks", name], " · ");
    }

    let stage = entry.progress.as_ref().and_then(stage_of);
    let action = non_empty(entry.action.as_ref());
    let fallback = if entry.tooling && action.is_none() {
        "tooling"
    } else {
        "burning tokens"
    };
    let lead = entry
        .goal
        .as_deref()
        .or_else(|| stage.map(|(section, _)| section))
        .unwrap_or(fallback);

    join_filled(
        [
            lead,
            stage.map_or("", |(_, step)| step),
            action.unwrap_or(""),
        ],
        ":",
    )
}

fn stage_head(entry: &Entry, state: &AgentState, base: &str) -> String {
    if *state == AgentState::Bg && entry.agents > 0 {
        return format!(
            "finished · {} running",
            plural(entry.agents.try_into().unwrap_or(0), "task")
        );
    }

    if *state == AgentState::Busy {
        busy_text(entry)
    } else {
        base.to_owned()
    }
}

fn stage_suffix(entry: &Entry, state: &AgentState) -> String {
    if *state == AgentState::Busy {
        return if entry.agents > 0 {
            format!(
                " · {}",
                plural(entry.agents.try_into().unwrap_or(0), "agent")
            )
        } else {
            String::new()
        };
    }

    if *state != AgentState::Waiting {
        return String::new();
    }

    if entry.proposals > 0 {
        return format!(
            " · {} · {REVIEW_KEY} to review",
            plural(entry.proposals.try_into().unwrap_or(0), "proposal")
        );
    }

    non_empty(entry.tool.as_ref()).map_or_else(String::new, |tool| format!(" · {tool}"))
}

/// The elapsed time shown: from the first second while working, only from a minute on for a wait or a finish.
fn state_time(state: &AgentState, millis: Option<f64>) -> String {
    let timed = matches!(
        state,
        AgentState::Busy | AgentState::Waiting | AgentState::Done | AgentState::Bg
    );

    match millis {
        Some(value) if timed && (*state == AgentState::Busy || value >= MINUTE_MS) => {
            duration_text(value, *state == AgentState::Busy)
        }
        _ => String::new(),
    }
}

/// The state's status line with its detail. Time shows from the first second while working, but only from a minute on for a wait or a finish.
#[must_use]
pub fn state_text(entry: &Entry, now: f64) -> StatusLine {
    let Some(state) = entry.state.as_ref() else {
        return StatusLine::plain("", Color::Grey);
    };
    let (base, color) = base_text(state);
    // a working card times the call that is running, else the turn
    let from = if *state == AgentState::Busy && entry.action_since.is_some() {
        entry.action_since
    } else {
        entry.since
    };
    let millis = from.map(|start| now - start);
    let time = state_time(state, millis);
    let tint = millis.and_then(|value| time_tint(state, value));
    let mut line = StatusLine::plain(
        &format!(
            "{}{}",
            stage_head(entry, state, base),
            stage_suffix(entry, state)
        ),
        color,
    );

    if !time.is_empty() {
        if let Some(found) = tint.filter(|found| *found != color) {
            line.tint = Some(Tint {
                text: time.clone(),
                color: found,
            });
        }
        line.time = Some(time);
    }

    line
}

fn color_named(name: &str) -> Color {
    Color::from_name(name).unwrap_or(Color::Grey)
}

/// The words of a card's status line: its headline, then its chips. A working card keeps what it is doing, and a card of an agent with a clock keeps the clock.
fn card_text(card: &StateCard, entry: &Entry, now: f64) -> StatusLine {
    let agent = entry.state.as_ref().map(|_| state_text(entry, now));
    let working = if card.headline.key == "run.working" {
        agent.as_ref()
    } else {
        None
    };
    let head = working.map_or(card.headline.text.as_str(), |line| line.text.as_str());
    let text = std::iter::once(head)
        .chain(card.chips.iter().map(|chip| chip.text.as_str()))
        .collect::<Vec<_>>()
        .join(" · ");
    let color = working.map_or_else(|| color_named(&card.headline.color), |line| line.color);
    let mut line = agent.unwrap_or_else(|| StatusLine::plain("", color));

    line.text = text;
    line.color = color;

    line
}

/// `line` as `bar time words task`, the bar hard left; a card with a task but no bar reads `time words - task`. Task
/// counts follow the words as `words · counts - task`, ahead of the title so that a narrow card trims the title first.
fn with_task(line: StatusLine, entry: &Entry) -> StatusLine {
    let task = non_empty(entry.task.as_ref()).unwrap_or("");
    let counts = non_empty(entry.tasks.as_ref());

    if let Some(progress) = &entry.progress {
        let bar = bar_text(&progress.bar);
        let counted = counts.map(|counts| {
            if task.is_empty() {
                format!("· {counts}")
            } else {
                format!("· {counts} -")
            }
        });
        let text = join_filled(
            [
                bar.as_str(),
                line.time.as_deref().unwrap_or(""),
                line.text.as_str(),
                counted.as_deref().unwrap_or(""),
                task,
            ],
            " ",
        );

        return StatusLine {
            text,
            bar: Some(progress.bar.clone()),
            ..line
        };
    }

    let mut plain = line.plain_text();
    if let Some(counts) = counts {
        plain = format!("{plain} · {counts}");
    }
    let text = if task.is_empty() {
        plain
    } else {
        format!("{plain} - {task}")
    };

    StatusLine { text, ..line }
}

const fn is_attention(state: Option<&AgentState>) -> bool {
    matches!(
        state,
        Some(AgentState::Waiting | AgentState::Done | AgentState::Bg)
    )
}

fn is_busy_or_attention(state: Option<&AgentState>) -> bool {
    state == Some(&AgentState::Busy) || is_attention(state)
}

/// The status line of an entry that is flagged: unreadable, cleanup failed, kept by the sweep, unsaved work, a local review, a cleanup or icebox suggestion, a raised class waiting on a restart.
fn flagged_status(entry: &Entry) -> Option<StatusLine> {
    let state = entry.state.as_ref();

    if let Some(fault) = non_empty(entry.fault.as_ref()) {
        return Some(StatusLine::plain(&format!("error: {fault}"), Color::Red));
    }

    if let Some(error) = non_empty(entry.error.as_ref()) {
        return Some(StatusLine::plain(
            &format!("cleanup failed: {error}"),
            Color::Red,
        ));
    }

    if let Some(block) = non_empty(entry.blocked.as_ref()) {
        return (block == "merged-unsaved")
            .then(|| StatusLine::plain("merged · unsaved work", Color::Yellow));
    }

    if entry.marks.unsaved {
        return Some(StatusLine::plain("ended · unsaved work", Color::Red));
    }

    let resting = entry.section == Section::LocalReview && is_resting(state);

    if let Some(review) = non_empty(entry.local_review.as_ref()).filter(|_| resting) {
        return Some(StatusLine::plain(
            &format!("review: {}", strip_control(review)),
            Color::Purple,
        ));
    }

    if let Some(cleanup) =
        non_empty(entry.cleanup.as_ref()).filter(|_| !is_busy_or_attention(state))
    {
        return Some(StatusLine::plain(
            &format!("ready for cleanup: {cleanup}"),
            Color::Cyan,
        ));
    }

    if let Some(hint) = non_empty(entry.idle_hint.as_ref()).filter(|_| !is_attention(state)) {
        return Some(StatusLine::plain(hint, Color::Cyan));
    }

    if entry.marks.priority_stuck && !is_busy_or_attention(state) {
        return Some(StatusLine::plain(
            "priority raised · restart to apply",
            Color::Yellow,
        ));
    }

    None
}

/// An entry's status line, by priority: unreadable, cleanup failed, kept by the sweep, unsaved work, an icebox suggestion (unless the agent wants you), a raised class waiting on a restart (unless the agent is working or wants you), then `claude status - task status`.
#[must_use]
pub fn status_for(entry: &Entry, now: f64) -> Option<StatusLine> {
    if let Some(flagged) = flagged_status(entry) {
        return Some(flagged);
    }

    if entry.marks.asleep {
        return Some(with_task(
            StatusLine::plain("asleep · machine busy", Color::Yellow),
            entry,
        ));
    }

    if entry.state == Some(AgentState::Done) && entry.finish == Some(Finish::Stalled) {
        return Some(with_task(
            StatusLine::plain("stopped · work left", Color::Yellow),
            entry,
        ));
    }

    if let Some(card) = &entry.card {
        return Some(with_task(card_text(card, entry, now), entry));
    }

    // an orchestration tab has no task, so no suffix
    let claude = if entry.state.is_some() {
        state_text(entry, now)
    } else if non_empty(entry.task.as_ref()).is_some() || non_empty(entry.tasks.as_ref()).is_some()
    {
        StatusLine::plain("no session", Color::Grey)
    } else {
        return None;
    };

    Some(with_task(claude, entry))
}

pub(crate) fn is_js_space(letter: char) -> bool {
    matches!(u32::from(letter), 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

/// The longest start of `rest` that fits `width` columns.
fn head_of(rest: &str, width: usize) -> String {
    let mut head = String::new();

    for letter in rest.chars() {
        let mut longer = head.clone();
        longer.push(letter);

        if text_width(&longer) > width {
            break;
        }
        head = longer;
    }

    head
}

/// Splits off whole rows of `word` while it is wider than `width`; the remainder is what is left.
fn split_long(word: &str, width: usize, lines: &mut Vec<String>) -> String {
    let mut rest = word.to_owned();

    while text_width(&rest) > width {
        let head = head_of(&rest, width);

        if head.is_empty() {
            break;
        }
        rest = rest.chars().skip(head.chars().count()).collect();
        lines.push(head);
    }

    rest
}

/// `text` broken at spaces into lines of at most `width` columns; an over-long word is split.
#[must_use]
pub fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut line = String::new();

    for word in text.split(is_js_space).filter(|part| !part.is_empty()) {
        if text_width(word) > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        let rest = split_long(word, width, &mut lines);
        let joined = text_width(&line)
            .saturating_add(1)
            .saturating_add(text_width(&rest));

        if rest.is_empty() {
            continue;
        }

        if line.is_empty() {
            line = rest;
        } else if joined <= width {
            line.push(' ');
            line.push_str(&rest);
        } else {
            lines.push(std::mem::replace(&mut line, rest));
        }
    }

    if !line.is_empty() {
        lines.push(line);
    }

    if lines.is_empty() {
        lines.push(String::new());
    }

    lines
}

/// A status row with decorator badges after its text, in parts: the status text, the badges, the padding, then the edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadgedRow {
    pub status: String,
    pub badges: Vec<Badge>,
    pub pad: String,
    pub edge: String,
}

struct Badged {
    text: String,
    badges: Vec<Badge>,
    pad: String,
}

/// `text` and `badges` fitted to `room` columns: the badges follow the text; a short room cuts them first, down to `MIN_BADGE_COLS`, then the text.
fn fit_with_badges(text: &str, badges: &[Badge], room: usize) -> Badged {
    let want = badges
        .iter()
        .enumerate()
        .fold(0_usize, |sum, (index, badge)| {
            sum.saturating_add(usize::from(index > 0))
                .saturating_add(text_width(&badge.text))
        });
    let spare = room
        .saturating_sub(text_width(text))
        .saturating_sub(1)
        .max(MIN_BADGE_COLS);
    let badge_cols = want.min(spare).min(room.saturating_sub(1));
    let fits = text_width(text)
        .saturating_add(1)
        .saturating_add(badge_cols)
        <= room;
    let fitted = if fits {
        text.to_owned()
    } else {
        fit(text, room.saturating_sub(badge_cols).saturating_sub(1))
    };
    let mut kept: Vec<Badge> = Vec::new();
    let mut used = 0_usize;

    for badge in badges {
        let gap = usize::from(!kept.is_empty());
        let left = badge_cols.saturating_sub(used).saturating_sub(gap);

        if left == 0 {
            break;
        }
        let cut = if text_width(&badge.text) <= left {
            badge.text.clone()
        } else {
            fit(&badge.text, left)
                .trim_end_matches(is_js_space)
                .to_owned()
        };

        if cut.is_empty() {
            break;
        }
        used = used.saturating_add(gap).saturating_add(text_width(&cut));
        let cut_short = cut != badge.text;
        kept.push(Badge {
            text: cut,
            color: badge.color.clone(),
        });

        if cut_short {
            break;
        }
    }

    let shown = text_width(&fitted).saturating_add(if kept.is_empty() {
        0
    } else {
        used.saturating_add(1)
    });

    Badged {
        text: fitted,
        badges: kept,
        pad: " ".repeat(room.saturating_sub(shown)),
    }
}

/// `text` (the indent and the status text) and `badges` fitted to `inner` columns, the edge (gauge or PR chips) at the right.
#[must_use]
pub fn badged_row(text: &str, badges: &[Badge], edge: Option<&str>, inner: usize) -> BadgedRow {
    let edge_cols = edge
        .filter(|value| inner > text_width(value).saturating_add(MIN_STATUS_COLS))
        .map_or(0, |value| text_width(value).saturating_add(1));
    let fitted = fit_with_badges(text, badges, inner.saturating_sub(edge_cols));

    BadgedRow {
        status: fitted.text,
        badges: fitted.badges,
        pad: fitted.pad,
        edge: match edge {
            Some(value) if edge_cols > 0 => format!(" {value}"),
            _ => String::new(),
        },
    }
}
