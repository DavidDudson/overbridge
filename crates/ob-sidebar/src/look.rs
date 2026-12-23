//! How a card's facts look: PR health icons, the tab badge, the context gauge, the last-turn receipt and the title tone
//! (`card-look.ts`, `pr-look.ts`, `tab-badge.ts`, `gauge.ts` and the duration of `history-report.ts`).

use ob_proto::agent::AgentState;
use ob_state::Group;
use ob_termtext::{Color, text_width};
use serde::Deserialize;

use crate::num::whole;

/// What a PR needs, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Health {
    Conflict,
    Failing,
    Waiting,
    Ready,
}

impl Health {
    /// The icon, its pulsing twin, the colour and the rank of the health (`HEALTH_LOOK`).
    const fn look(self) -> (&'static str, &'static str, Color, i64) {
        match self {
            Self::Conflict => ("\u{f0241}", "\u{f0238}", Color::Red, 0),
            Self::Failing => ("\u{f0159}", "\u{f0159}", Color::Red, 2),
            Self::Waiting => ("\u{f0996}", "\u{f0996}", Color::Yellow, 3),
            Self::Ready => ("\u{f05e0}", "\u{f05e0}", Color::Green, 5),
        }
    }

    /// The health a claimed PR in `status` has; none for a PR that is merged, closed or unread, which no chip describes (`prHealthInput`).
    fn of_status(status: &str) -> Option<Self> {
        match status {
            "conflict" => Some(Self::Conflict),
            "failing" => Some(Self::Failing),
            "pending" | "blocked" => Some(Self::Waiting),
            "mergeable" => Some(Self::Ready),
            _ => None,
        }
    }
}

/// The icon of a PR in `status` as the expanded card shows it.
pub(crate) fn status_icon(status: &str) -> Option<&'static str> {
    Health::of_status(status).map(|health| health.look().0)
}

/// One row's icon in a badge; an icon with an `alt` pulses between the two.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BadgeIcon {
    pub icon: String,
    #[serde(default)]
    pub alt: Option<String>,
    pub color: String,
    pub rank: i64,
}

/// What the sidebar shows for an orchestration tab that lists things: a count and one icon per row, worst first.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TabBadge {
    pub count: u64,
    #[serde(default)]
    pub icons: Vec<BadgeIcon>,
    #[serde(default)]
    pub summary: Option<String>,
    /// The clock the sidebar animates this badge at.
    #[serde(default)]
    pub at: Option<f64>,
}

impl TabBadge {
    /// The colour of the whole status line: the worst icon's, grey when nothing is listed (`badgeColor`).
    #[must_use]
    pub fn color(&self) -> Color {
        self.icons.first().map_or(Color::Grey, |icon| {
            Color::from_name(&icon.color).unwrap_or(Color::Grey)
        })
    }
}

/// The badge of a list of PR statuses, one health icon each (`badgeOf`).
pub(crate) fn badge_of_statuses<'a>(statuses: impl Iterator<Item = &'a str>) -> TabBadge {
    let mut icons: Vec<BadgeIcon> = statuses
        .filter_map(Health::of_status)
        .map(|health| {
            let (icon, alt, color, rank) = health.look();

            BadgeIcon {
                icon: icon.to_owned(),
                alt: Some(alt.to_owned()),
                color: color_name(color).to_owned(),
                rank,
            }
        })
        .collect();

    icons.sort_by_key(|icon| icon.rank);

    TabBadge {
        count: u64::try_from(icons.len()).unwrap_or(0),
        icons,
        summary: None,
        at: None,
    }
}

const fn color_name(color: Color) -> &'static str {
    match color {
        Color::Red => "red",
        Color::Green => "green",
        Color::Yellow => "yellow",
        Color::Blue => "blue",
        Color::Purple => "purple",
        Color::Cyan => "cyan",
        Color::Grey => "grey",
    }
}

/// `text` cut to `width` columns on a space, ending in `…` when something went.
fn fit_text(text: &str, width: usize) -> String {
    if text_width(text) <= width {
        return text.to_owned();
    }

    let mut out = String::new();

    for word in text.split(' ') {
        if text_width(&format!("{out} {word} …")) > width {
            return format!("{out} …").trim_start().to_owned();
        }
        out = if out.is_empty() {
            word.to_owned()
        } else {
            format!("{out} {word}")
        };
    }

    out
}

/// `a` and `b` taking turns every half second (`alternate`).
pub(crate) fn alternate<'a>(first: &'a str, second: &'a str, now: f64) -> &'a str {
    if (now / 500.0).floor() % 2.0 == 0.0 {
        first
    } else {
        second
    }
}

/// The icons as a status line fitted to `width` columns; what does not fit becomes `+N`. A pulsing icon alternates between two glyphs when `animated` (`badgeText`).
#[must_use]
pub fn badge_text(badge: &TabBadge, width: usize, now: f64, animated: bool) -> String {
    if badge.count == 0 {
        return "nothing waiting".to_owned();
    }

    if let Some(summary) = &badge.summary {
        return fit_text(summary, width);
    }

    let total = badge.icons.len();
    let mut out = String::new();

    for (index, icon) in badge.icons.iter().enumerate() {
        let glyph = match &icon.alt {
            Some(alt) if animated && *alt != icon.icon => alternate(&icon.icon, alt, now),
            Some(_) | None => icon.icon.as_str(),
        };
        let more = total.saturating_sub(index).saturating_sub(1);
        let reserve = if more > 0 {
            text_width(&format!(" +{more}"))
        } else {
            0
        };

        if text_width(&format!("{out}{glyph}")).saturating_add(reserve) > width {
            return format!("{out} +{}", total.saturating_sub(index))
                .trim_start()
                .to_owned();
        }
        out.push_str(glyph);
    }

    out
}

/// What a busy card shows about the context window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Gauge {
    pub pct: u64,
    /// It was compacted not long ago.
    #[serde(default)]
    pub compacted: bool,
}

/// `▕███░░▏62%`, with a trailing ` ↻` after a compaction (`gaugeText`).
#[must_use]
pub fn gauge_text(gauge: Gauge) -> String {
    let filled =
        usize::try_from((gauge.pct.saturating_mul(5).saturating_add(50)) / 100).unwrap_or(0);

    format!(
        "▕{}{}▏{}%{}",
        "█".repeat(filled),
        "░".repeat(5_usize.saturating_sub(filled)),
        gauge.pct,
        if gauge.compacted { " ↻" } else { "" }
    )
}

/// What a finished turn did, for the selected card.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct Receipt {
    pub ms: f64,
    #[serde(default)]
    pub edits: u64,
    #[serde(default)]
    pub errors: u64,
}

/// A span as the reports write it: `850ms`, `4.2s`, `3m05s`, `1h02m` (`duration` of `src/history-report.ts`).
fn report_duration(ms: f64) -> String {
    if ms < 1000.0 {
        return format!("{}ms", whole(ms.round()));
    }

    if ms < 10_000.0 {
        // toFixed rounds an exact tie up, where the formatter rounds it to even
        let tie = (ms % 500.0 - 250.0).abs() < f64::EPSILON;
        let tenths = if tie {
            whole((ms + 50.0) / 100.0)
        } else {
            whole((ms / 100.0).round())
        };

        return format!("{}.{}s", tenths / 10, tenths % 10);
    }

    let secs = whole((ms / 1000.0).round());

    if secs < 60 {
        return format!("{secs}s");
    }

    let mins = secs / 60;

    if mins < 60 {
        format!("{mins}m{:02}s", secs % 60)
    } else {
        format!("{}h{:02}m", mins / 60, mins % 60)
    }
}

/// `last turn 2m14s · 3 edits · 1 error`; a count of zero is left out (`receiptText`).
#[must_use]
pub fn receipt_text(receipt: &Receipt) -> String {
    let count =
        |amount: u64, noun: &str| format!("{amount} {noun}{}", if amount == 1 { "" } else { "s" });
    let mut parts = vec![format!("last turn {}", report_duration(receipt.ms))];

    if receipt.edits > 0 {
        parts.push(count(receipt.edits, "edit"));
    }

    if receipt.errors > 0 {
        parts.push(count(receipt.errors, "error"));
    }

    parts.join(" · ")
}

/// How a title is painted: a colour, a bold colour, or dimmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Color(Color),
    Bold(Color),
    Dim,
}

/// The title tone of a card in `group`, so one colour means one thing: bold red a failure and bold yellow anything else
/// that waits on you, blue an agent working, dim the rest.
pub(crate) const fn group_tone(group: Group) -> Tone {
    match group {
        Group::Stuck | Group::CiFailing | Group::Conflict => Tone::Bold(Color::Red),
        Group::CommentProposals
        | Group::WaitingForInput
        | Group::PlanToApprove
        | Group::Requests
        | Group::ReviewReady
        | Group::ChangesRequested => Tone::Bold(Color::Yellow),
        Group::Working => Tone::Color(Color::Blue),
        Group::WaitingOnChecks
        | Group::WaitingOnOthers
        | Group::Idle
        | Group::Done
        | Group::Iceboxed => Tone::Dim,
    }
}

/// The title tone of a card with no group (a review environment), from its agent: none leaves a working card plain (`titleTone`). Red for a card with a problem is the caller's.
pub(crate) const fn title_tone(state: Option<&AgentState>, has_task: bool) -> Option<Tone> {
    match state {
        Some(AgentState::Waiting) => Some(Tone::Bold(Color::Yellow)),
        Some(AgentState::Done) => Some(Tone::Color(Color::Green)),
        Some(AgentState::Bg) => Some(Tone::Color(Color::Cyan)),
        Some(AgentState::Empty | AgentState::Idle) => Some(Tone::Dim),
        None if has_task => Some(Tone::Dim),
        None | Some(AgentState::Busy | AgentState::End | AgentState::Unrecognized(_)) => None,
    }
}

/// The CI state of an expanded card's worst PR: its rank and words (`CI_RANK`).
pub(crate) fn ci_rank(status: &str) -> Option<(u8, &'static str)> {
    match status {
        "failing" => Some((3, "failing")),
        "pending" => Some((2, "pending")),
        "mergeable" | "merged" => Some((1, "passing")),
        _ => None,
    }
}
