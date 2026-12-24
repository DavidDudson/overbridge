//! What a card says of a workspace's top cache: its label and age.

use ob_state::{Headline, card_id, sidebar_label};

use crate::entry::{Entry, Section};

/// A top cache older than this dims its card: the PR and title data on it may be out of date.
pub const STALE_CACHE_MS: f64 = 900_000.0;

const UNKNOWN_GLYPH: &str = "\u{b7}";

/// The item id, then the task name (`ENG-12: add dark mode`); the task name alone with no item.
#[must_use]
pub fn card_label(ws: &str, cache: &Headline) -> String {
    let name = sidebar_label(ws, cache);

    card_id(cache).map_or_else(|| name.clone(), |id| format!("{id}: {name}"))
}

/// Whether a cache written at `at` is stale at `now`; a cache with no time is not judged.
#[must_use]
pub fn cache_is_stale(at: Option<f64>, now: f64) -> bool {
    at.is_some_and(|written| written > 0.0 && now - written > STALE_CACHE_MS)
}

/// A card for an entry that could not be read: its label and why, no agent state.
#[must_use]
pub fn fault_entry(tab: &str, section: Section, fault: &str, label: Option<&str>) -> Entry {
    Entry {
        tab: tab.to_owned(),
        section,
        glyph: UNKNOWN_GLYPH.to_owned(),
        label: label.unwrap_or(tab).to_owned(),
        fault: Some(fault.to_owned()),
        ..Entry::default()
    }
}
