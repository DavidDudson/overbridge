//! Work's Held view: every frozen or iceboxed workspace, from the sidebar's cards.

use ob_gui_api::Card;
use ob_worklist::age_since;

use crate::lines::{ViewLine, error_line};
use crate::worklist::natural_key;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldWorkspaceRow {
    pub ws: String,
    /// The ticket's or PR's, which heads the row in place of the name.
    pub title: Option<String>,
    /// `iceboxed`, `paused`, or what it waits on.
    pub why: String,
    /// How long it has been held; empty when the server does not say.
    pub age: String,
    /// Each claim.
    pub detail: String,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldWorkspaceList {
    /// The pane's last refusal or warning, a refused thaw among them.
    pub above: Vec<ViewLine>,
    pub rows: Vec<HeldWorkspaceRow>,
    /// Said when there is no row.
    pub empty: &'static str,
}

/// The held workspaces and which one the keys act on.
#[derive(Debug, Default)]
pub(crate) struct HeldWorkspaces {
    entries: Vec<Entry>,
    picked: Option<String>,
    at: usize,
    unread: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    ws: String,
    title: Option<String>,
    why: String,
    since: Option<u64>,
    detail: String,
}

impl Entry {
    fn of(card: &Card) -> Self {
        let claims = card.claims.iter().map(|claim| {
            let branch = claim
                .branch
                .as_ref()
                .map_or_else(String::new, |branch| format!(":{branch}"));
            let pr = claim
                .pr
                .map_or_else(String::new, |number| format!(" #{number}"));

            format!("{}{branch}{pr}", claim.repo)
        });
        let hold = card.face.hold.as_ref();

        Self {
            ws: card.ws.clone(),
            title: card.face.title.clone(),
            why: hold.map_or_else(|| "iceboxed".to_owned(), |hold| hold.label.clone()),
            since: hold.and_then(|hold| hold.since),
            detail: claims.collect::<Vec<_>>().join(" · "),
        }
    }

    fn matches(&self, words: &[String]) -> bool {
        let title = self.title.as_deref().unwrap_or_default();
        let text = format!("{} {title} {} {}", self.ws, self.why, self.detail).to_lowercase();

        words.iter().all(|word| text.contains(word.as_str()))
    }
}

fn words(filter: &str) -> Vec<String> {
    filter.split_whitespace().map(str::to_lowercase).collect()
}

impl HeldWorkspaces {
    /// Oldest first, the ones of unknown age last.
    pub(crate) fn set(&mut self, cards: &[Card], unread: Option<&'static str>) {
        let mut entries: Vec<Entry> = cards
            .iter()
            .filter(|card| card.iceboxed)
            .map(Entry::of)
            .collect();
        entries
            .sort_by_cached_key(|entry| (entry.since.unwrap_or(u64::MAX), natural_key(&entry.ws)));
        self.entries = entries;
        self.unread = unread;
    }

    fn shown(&self, filter: &str) -> Vec<&Entry> {
        let words = words(filter);

        self.entries
            .iter()
            .filter(|entry| entry.matches(&words))
            .collect()
    }

    /// The picked workspace's row, else the row where it was.
    fn cursor_in(&self, shown: &[&Entry]) -> usize {
        self.picked
            .as_ref()
            .and_then(|ws| shown.iter().position(|entry| &entry.ws == ws))
            .unwrap_or_else(|| self.at.min(shown.len().saturating_sub(1)))
    }

    pub(crate) fn cursor(&self, filter: &str) -> usize {
        self.cursor_in(&self.shown(filter))
    }

    pub(crate) fn selected(&self, filter: &str) -> Option<&str> {
        let shown = self.shown(filter);

        shown
            .get(self.cursor_in(&shown))
            .map(|entry| entry.ws.as_str())
    }

    pub(crate) fn move_by(&mut self, filter: &str, to: impl FnOnce(usize, usize) -> usize) {
        let shown = self.shown(filter);
        let at = to(self.cursor_in(&shown), shown.len());
        let picked = shown.get(at).map(|entry| entry.ws.clone());
        self.at = at;
        self.picked = picked;
    }

    pub(crate) fn list(
        &self,
        filter: &str,
        now_ms: i64,
        refused: Option<&str>,
    ) -> HeldWorkspaceList {
        let shown = self.shown(filter);
        let cursor = self.cursor_in(&shown);
        let rows = shown
            .iter()
            .enumerate()
            .map(|(at, entry)| HeldWorkspaceRow {
                ws: entry.ws.clone(),
                title: entry.title.clone(),
                why: entry.why.clone(),
                age: entry
                    .since
                    .and_then(|since| i64::try_from(since).ok())
                    .map_or_else(String::new, |since| age_since(since, now_ms)),
                detail: entry.detail.clone(),
                selected: at == cursor,
            })
            .collect();

        HeldWorkspaceList {
            above: refused.map(error_line).into_iter().collect(),
            rows,
            empty: if self.entries.is_empty() {
                self.unread.unwrap_or("No frozen or iceboxed workspaces.")
            } else {
                "No held workspace matches the filter."
            },
        }
    }
}
