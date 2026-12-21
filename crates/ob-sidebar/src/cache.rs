//! What a card says of a workspace's top cache: its label, item id and age (`cardLabel`, `cardId` and `cacheIsStale` of the TypeScript).

use serde::Deserialize;

use crate::entry::{Entry, Section};

/// A top cache older than this dims its card: the PR and title data on it may be out of date.
pub const STALE_CACHE_MS: f64 = 900_000.0;

/// The glyph of a card with no agent state.
const UNKNOWN_GLYPH: &str = "\u{b7}";

/// The fields of a top cache a card's label reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Headline {
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// A title without its conventional-commit prefix (`feat(scope): add x` is `add x`), or itself when nothing is left.
fn strip_conventional(title: &str) -> String {
    const TYPES: [&str; 11] = [
        "feat", "fix", "chore", "docs", "style", "refactor", "perf", "test", "build", "ci",
        "revert",
    ];
    let lower = title.to_ascii_lowercase();
    let stripped = TYPES
        .iter()
        .find(|word| lower.starts_with(**word))
        .and_then(|word| {
            let mut rest = title.get(word.len()..)?;

            if let Some(open) = rest.strip_prefix('(') {
                rest = open.split_once(')')?.1;
            }

            rest = rest.strip_prefix('!').unwrap_or(rest);

            rest.strip_prefix(':')
                .map(|after| after.trim_start().to_owned())
        });
    let trimmed = stripped.as_deref().unwrap_or(title).trim();

    if trimmed.is_empty() {
        title.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// The headline without its first word, when it has a second one; a headline that starts with a space is kept whole.
fn headline_title(headline: &str) -> Option<String> {
    if !headline.contains(' ') {
        return None;
    }

    if headline.starts_with(char::is_whitespace) {
        return Some(headline.to_owned());
    }

    Some(
        headline
            .trim_start_matches(|letter: char| !letter.is_whitespace())
            .trim_start()
            .to_owned(),
    )
}

/// The title a card shows: the item's title with no id and no conventional prefix, else the workspace name.
#[must_use]
pub fn sidebar_label(ws: &str, cache: &Headline) -> String {
    let title = cache
        .title
        .clone()
        .or_else(|| cache.headline.as_deref().and_then(headline_title));

    match title {
        Some(text) if !text.is_empty() => strip_conventional(&text),
        Some(_) | None => ws.to_owned(),
    }
}

/// The work item id a card shows: `#12` for a numeric id, else the key as written; none with no headline.
#[must_use]
pub fn card_id(cache: &Headline) -> Option<String> {
    let id = cache
        .headline
        .as_deref()?
        .split_whitespace()
        .next()
        .filter(|_| {
            !cache
                .headline
                .as_deref()
                .is_some_and(|text| text.starts_with(char::is_whitespace))
        })?;

    Some(if id.chars().all(|digit| digit.is_ascii_digit()) {
        format!("#{id}")
    } else {
        id.to_owned()
    })
}

/// The card's label: the item id, then the task name (`ENG-12: add dark mode`); the task name alone when no item is known.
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
