//! The Changelog screen: the user-facing entries and the releases' technical notes, with what is new since last seen.
//! The shell hands in the entries built into the window; the releases are read from the server.

use ob_gui_api::{Key, KeyOutcome, Modifiers, Token};
use ob_proto::gui::{Release, Releases};
use serde::{Deserialize, Serialize};

use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::lines::{Span, ViewLine};
use crate::slot::Slot;

/// The most lines drawn of one release's notes.
const BODY_LINES: usize = 40;

/// One user-facing entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangelogNote {
    /// Stable across releases.
    pub id: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub group: String,
    pub title: String,
    pub summary: String,
    pub breaking: bool,
}

/// What the user has seen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangelogSeen {
    pub entries: Vec<String>,
    /// The newest release tag seen; none before the releases were first read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ChangelogSide {
    #[default]
    News,
    Technical,
}

#[derive(Debug, Default)]
pub struct ChangelogPane {
    notes: Vec<ChangelogNote>,
    releases: Slot<Releases>,
    side: ChangelogSide,
    /// What had been seen when the screen was opened, which its marks are against.
    baseline: ChangelogSeen,
}

fn dot(new: bool) -> Span {
    Span::new(if new { "●" } else { " " }, Token::Signal)
}

const fn line(spans: Vec<Span>) -> ViewLine {
    ViewLine {
        spans,
        selected: false,
    }
}

fn text(new: bool, content: impl Into<String>, token: Token) -> ViewLine {
    line(vec![dot(new), Span::new(content.into(), token)])
}

/// A line of GitHub's generated notes without its author and link: `* title by @user in <url>/pull/7` reads
/// `- title (#7)`.
fn note_line(raw: &str) -> Option<String> {
    let raw = plain(raw.trim_end());
    if raw.is_empty() || raw.starts_with("**Full Changelog**") {
        return None;
    }
    let Some(item) = raw.strip_prefix("* ").or_else(|| raw.strip_prefix("- ")) else {
        return Some(raw.trim_start_matches('#').trim_start().to_owned());
    };
    let shown = item.rsplit_once(" by @").map_or_else(
        || item.to_owned(),
        |(title, by)| match by.rsplit_once("/pull/") {
            Some((_, number)) => format!("{title} (#{number})"),
            None => title.to_owned(),
        },
    );

    Some(format!("- {shown}"))
}

impl ChangelogPane {
    /// `notes` in any order; they are drawn newest first.
    #[must_use]
    pub fn new(mut notes: Vec<ChangelogNote>) -> Self {
        notes.sort_by(|one, two| two.date.cmp(&one.date).then_with(|| one.id.cmp(&two.id)));

        Self {
            notes,
            ..Self::default()
        }
    }

    /// Returns whether to redraw.
    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        self.releases.refresh(fetch, key)
    }

    /// Marks what is new against `seen` until the next open.
    pub fn open(&mut self, seen: &ChangelogSeen) {
        self.baseline.clone_from(seen);
    }

    /// Everything listed now, as seen. The releases keep `before`'s tag until they are read.
    #[must_use]
    pub fn seen(&self, before: &ChangelogSeen) -> ChangelogSeen {
        ChangelogSeen {
            entries: self.notes.iter().map(|note| note.id.clone()).collect(),
            release: self
                .releases
                .model()
                .and_then(|read| read.releases.first())
                .map(|release| release.tag.clone())
                .or_else(|| before.release.clone()),
        }
    }

    /// Whether an entry is not in `seen`.
    #[must_use]
    pub fn unseen(&self, seen: &ChangelogSeen) -> bool {
        self.notes
            .iter()
            .any(|note| !seen.entries.contains(&note.id))
    }

    #[must_use]
    pub const fn side(&self) -> ChangelogSide {
        self.side
    }

    pub const fn set_side(&mut self, side: ChangelogSide) {
        self.side = side;
    }

    pub fn key(&mut self, key: &Key) -> KeyOutcome {
        let side = match key.name.as_str() {
            "left" if key.modifiers == Modifiers::NONE => ChangelogSide::News,
            "right" if key.modifiers == Modifiers::NONE => ChangelogSide::Technical,
            _ => return KeyOutcome::Ignored,
        };
        self.side = side;

        KeyOutcome::Consumed
    }

    #[must_use]
    pub fn view_keys(&self) -> Vec<ViewKey> {
        vec![ViewKey::Releases]
    }

    #[must_use]
    pub fn view(&self) -> Vec<ViewLine> {
        match self.side {
            ChangelogSide::News => self.news(),
            ChangelogSide::Technical => self.technical(),
        }
    }

    fn news(&self) -> Vec<ViewLine> {
        if self.notes.is_empty() {
            return vec![text(false, "No entries in this build.", Token::InkMuted)];
        }

        self.notes
            .iter()
            .flat_map(|note| {
                let new = !self.baseline.entries.contains(&note.id);
                let breaking = if note.breaking { "BREAKING " } else { "" };

                [
                    line(vec![
                        dot(new),
                        Span::new(format!("{}  {}", note.date, note.group), Token::InkMuted),
                        Span::new(breaking, Token::StatusFailed),
                        Span::new(plain(&note.title), Token::InkBright),
                    ]),
                    text(false, plain(&note.summary), Token::InkMuted),
                    ViewLine::default(),
                ]
            })
            .collect()
    }

    /// The releases published since the baseline tag; all of them when it has aged out of the list.
    fn new_releases(&self, releases: &[Release]) -> usize {
        self.baseline.release.as_ref().map_or(0, |seen| {
            releases
                .iter()
                .position(|release| release.tag == *seen)
                .unwrap_or(releases.len())
        })
    }

    fn technical(&self) -> Vec<ViewLine> {
        let fault = self.releases.error().map(ViewLine::fault);
        let Some(read) = self.releases.model() else {
            return fault.map_or_else(
                || vec![text(false, "Loading release notes…", Token::Ink)],
                |fault| vec![fault],
            );
        };
        if read.releases.is_empty() {
            let empty = "No release notes read yet. The server loads them from GitHub, then keeps them for offline use.";

            return fault
                .into_iter()
                .chain([text(false, empty, Token::InkMuted)])
                .collect();
        }
        let new = self.new_releases(&read.releases);

        fault
            .into_iter()
            .chain(read.releases.iter().enumerate().flat_map(|(at, release)| {
                let date: String = release.at.chars().take(10).collect();
                let head = text(
                    at < new,
                    plain(&format!("{}  {date}", release.tag)),
                    Token::InkBright,
                );
                let body = release
                    .body
                    .lines()
                    .filter_map(note_line)
                    .take(BODY_LINES)
                    .map(|content| text(false, content, Token::Ink));

                std::iter::once(head)
                    .chain(body)
                    .chain([ViewLine::default()])
            }))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::fetch::FetchError;

    struct Held(&'static str);

    impl Fetch for Held {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    const RELEASES: &str = r###"{"releases":[
        {"tag":"v3","at":"2026-03-03T00:00:00Z","url":"u","body":"## What's Changed\n* feat: three by @dev in https://github.com/o/r/pull/7\n\n**Full Changelog**: x"},
        {"tag":"v2","at":"2026-02-02T00:00:00Z","url":"u","body":""}]}"###;

    fn note(id: &str, date: &str) -> ChangelogNote {
        ChangelogNote {
            id: id.to_owned(),
            date: date.to_owned(),
            group: "Added".to_owned(),
            title: format!("title {id}"),
            summary: format!("summary {id}"),
            breaking: false,
        }
    }

    fn drawn(pane: &ChangelogPane) -> Vec<String> {
        pane.view()
            .iter()
            .map(|row| {
                row.spans
                    .iter()
                    .map(|span| span.text.as_str())
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("|")
            })
            .filter(|row| !row.is_empty())
            .collect()
    }

    fn pane(seen: &ChangelogSeen) -> ChangelogPane {
        let mut pane =
            ChangelogPane::new(vec![note("old", "2026-01-01"), note("new", "2026-02-01")]);
        pane.open(seen);

        pane
    }

    fn seen(release: Option<&str>) -> ChangelogSeen {
        ChangelogSeen {
            entries: vec!["old".to_owned()],
            release: release.map(str::to_owned),
        }
    }

    #[test]
    fn entries_read_newest_first_with_the_unseen_one_marked() {
        assert_eq!(
            drawn(&pane(&seen(None))),
            [
                "\u{25cf}|2026-02-01  Added|title new",
                " |summary new",
                " |2026-01-01  Added|title old",
                " |summary old",
            ]
        );
    }

    #[test]
    fn releases_after_the_seen_tag_are_marked_and_their_notes_tidied() {
        let mut pane = pane(&seen(Some("v2")));
        pane.refresh(&Held(RELEASES), &ViewKey::Releases);
        pane.key(&Key {
            name: "right".to_owned(),
            modifiers: Modifiers::NONE,
        });

        assert_eq!(
            drawn(&pane),
            [
                "\u{25cf}|v3  2026-03-03",
                " |What's Changed",
                " |- feat: three (#7)",
                " |v2  2026-02-02",
            ]
        );
    }

    #[test]
    fn what_is_seen_covers_every_entry_and_the_newest_release_read() {
        let mut pane = pane(&ChangelogSeen::default());
        let before = pane.seen(&seen(Some("v1")));
        pane.refresh(&Held(RELEASES), &ViewKey::Releases);

        assert_eq!(before.release.as_deref(), Some("v1"));
        assert_eq!(pane.seen(&before).release.as_deref(), Some("v3"));
        assert_eq!(pane.seen(&before).entries, ["new", "old"]);
        assert!(pane.unseen(&seen(None)));
        assert!(!pane.unseen(&pane.seen(&before)));
    }
}
