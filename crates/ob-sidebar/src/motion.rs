//! What moves on a card: the busy clock hand, the pulsing glyphs and the clock a pulsing chip reads (`animate` of `src/sidebar-motion.ts`).

use std::borrow::Cow;

use ob_proto::agent::AgentState;

use crate::agent::glyph_for;
use crate::entry::Entry;
use crate::look::alternate;
use crate::num::whole;

/// A quarter turn of a clock hand per frame; every frame is one column wide like the static glyph, so no card reflows.
const BUSY_FRAMES: [&str; 4] = ["\u{f1456}", "\u{f144d}", "\u{f1450}", "\u{f1453}"];
/// What a waiting card pulses to.
const BELL: &str = "\u{f009a}";
/// What a card with background work pulses to.
const HOURGLASS_DONE: &str = "\u{f199f}";
/// What an ended card with unsaved work pulses to.
const FLASH: &str = "\u{f0241}";

/// `[sidebar] motion`: `off` keeps every glyph still, `while-active` animates a card only while its agent works or wants you.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    Off,
    #[default]
    WhileActive,
}

impl Motion {
    /// The mode a setting's text names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "off" => Some(Self::Off),
            "while-active" => Some(Self::WhileActive),
            _ => None,
        }
    }
}

/// How the cards move: the mode and how long each busy frame shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    pub motion: Motion,
    /// Milliseconds each busy frame shows; a frame cannot change faster than the sidebar redraws.
    pub frame_ms: f64,
}

impl Pace {
    /// A busy frame shows this long unless `[sidebar] frame-ms` says otherwise.
    pub const FRAME_MS: f64 = 1_000.0;
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            motion: Motion::default(),
            frame_ms: Self::FRAME_MS,
        }
    }
}

/// The busy frame showing at `now`: a pure function of the clock, so it costs no I/O and no timer.
fn busy_frame(now: f64, frame_ms: f64) -> &'static str {
    let frame_ms = if frame_ms > 0.0 {
        frame_ms
    } else {
        Pace::FRAME_MS
    };
    let turn = usize::try_from(whole(now / frame_ms) % 4).unwrap_or(0);

    BUSY_FRAMES.get(turn).copied().unwrap_or_default()
}

fn is_busy(entry: &Entry) -> bool {
    entry.state == Some(AgentState::Busy)
        && !has_fault(entry)
        && entry.glyph == glyph_for(Some(&AgentState::Busy))
}

fn has_fault(entry: &Entry) -> bool {
    entry.fault.as_deref().is_some_and(|text| !text.is_empty())
}

/// The glyph a card in its state pulses to, when it shows the state's own glyph: a bell on a wait, an hourglass turning over for background work, a flash on unsaved work.
fn pulse_to(entry: &Entry) -> Option<&'static str> {
    let state = entry.state.as_ref()?;
    let to = match state {
        AgentState::Waiting => BELL,
        AgentState::Bg => HOURGLASS_DONE,
        AgentState::End if entry.marks.unsaved => FLASH,
        AgentState::End
        | AgentState::Empty
        | AgentState::Idle
        | AgentState::Busy
        | AgentState::Done
        | AgentState::Unrecognized(_) => return None,
    };

    (!has_fault(entry) && entry.glyph == glyph_for(Some(state))).then_some(to)
}

fn has_pulsing_badge(entry: &Entry) -> bool {
    !has_fault(entry)
        && entry.badge.as_ref().is_some_and(|badge| {
            badge
                .icons
                .iter()
                .any(|icon| icon.alt.as_deref().is_some_and(|alt| alt != icon.icon))
        })
}

fn has_pr_conflict(entry: &Entry) -> bool {
    entry.prs.iter().any(|pr| pr.status == "conflict")
}

fn is_moving(entry: &Entry) -> bool {
    is_busy(entry)
        || has_pulsing_badge(entry)
        || has_pr_conflict(entry)
        || pulse_to(entry).is_some()
}

fn moved(entry: &Entry, now: f64, frame_ms: f64) -> Entry {
    let mut next = entry.clone();

    if is_busy(entry) {
        busy_frame(now, frame_ms).clone_into(&mut next.glyph);
    } else if let Some(to) = pulse_to(entry) {
        alternate(&entry.glyph, to, now).clone_into(&mut next.glyph);
        next.at = Some(now);
    }

    if has_pulsing_badge(entry)
        && let Some(badge) = next.badge.as_mut()
    {
        badge.at = Some(now);
    }

    if has_pr_conflict(entry) {
        next.at = Some(now);
    }

    next
}

/// `list` with each moving card drawn as it looks at `now`.
///
/// A busy card's glyph takes its frame; a waiting, background or unsaved card's glyph pulses; a badge or PR chip with a conflict is
/// stamped with the clock so it pulses. With `Motion::Off`, or nothing moving, the list itself comes back.
#[must_use]
pub fn animate(list: &[Entry], now: f64, pace: Pace) -> Cow<'_, [Entry]> {
    if pace.motion == Motion::Off || !list.iter().any(is_moving) {
        return Cow::Borrowed(list);
    }

    Cow::Owned(
        list.iter()
            .map(|entry| moved(entry, now, pace.frame_ms))
            .collect(),
    )
}
