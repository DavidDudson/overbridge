//! The list panes of the orchestration tabs: tickets and pull requests.
//!
//! Each holds the last model that read well and a cursor over its rows, and builds [`ViewLine`]s for the shell to draw. The shell
//! calls `refresh` when a `changed` frame names the view.

use std::collections::BTreeSet;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{Prs, Worklist};

use crate::call::{ActionCall, silence_toggle_call};
use crate::fetch::Fetch;
use crate::key::{PrKind, ViewKey};
use crate::lines::{Mark, Span, ViewLine, error_line, step};
use crate::prs::sections;
use crate::slot::Slot;
use crate::worklist::{
    Chip, ChipState, Query, Ready, chip_states, epic_text, has_epic, row_key, selected_after,
    ticket_rows,
};

/// A cursor key's move in rows, when the key is one.
fn delta(name: &str) -> Option<isize> {
    match name {
        "down" | "j" => Some(1),
        "up" | "k" => Some(-1),
        _other => None,
    }
}

const fn selected_at(mut line: ViewLine, on: bool) -> ViewLine {
    line.selected = on;

    line
}

/// The tickets of every repo, ranked by the server.
#[derive(Debug, Default)]
pub struct WorklistPane {
    slot: Slot<Worklist>,
    query: Query,
    chips: BTreeSet<Chip>,
    cursor: usize,
    wants_filter: bool,
    call: Option<ActionCall>,
    refused: Option<String>,
}

impl WorklistPane {
    /// An empty pane; nothing shows until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the tickets again, keeping the cursor on its ticket. Returns whether anything to draw changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let kept = self.selected_key();
        let changed = self.slot.refresh(fetch, &ViewKey::Worklist);
        self.reselect(kept.as_deref());

        changed
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub fn posted(&mut self, result: Result<(), String>) {
        self.refused = result.err();
    }

    fn silence_call(&self) -> Option<ActionCall> {
        let list = self.slot.model()?;
        let row = ticket_rows(list, &self.query, &self.chips)
            .get(self.cursor)
            .map(|row| row.work)?;

        (!row.url.is_empty()).then(|| silence_toggle_call(&row.url))
    }

    fn selected_key(&self) -> Option<String> {
        let list = self.slot.model()?;

        ticket_rows(list, &self.query, &self.chips)
            .get(self.cursor)
            .map(|row| row_key(row.work).to_owned())
    }

    fn reselect(&mut self, key: Option<&str>) {
        if let Some(list) = self.slot.model() {
            self.cursor = selected_after(
                &ticket_rows(list, &self.query, &self.chips),
                key,
                self.cursor,
            );
        }
    }

    pub fn set_filter(&mut self, filter: &str) {
        let kept = self.selected_key();
        filter.clone_into(&mut self.query.filter);
        self.reselect(kept.as_deref());
    }

    pub fn toggle(&mut self, chip: Chip) {
        let kept = self.selected_key();
        if !self.chips.remove(&chip) {
            self.chips.insert(chip);
        }
        self.reselect(kept.as_deref());
    }

    #[must_use]
    pub fn chips(&self) -> [ChipState; 3] {
        chip_states(self.slot.model(), &self.chips)
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.query.filter
    }

    pub const fn take_filter_focus(&mut self) -> bool {
        std::mem::replace(&mut self.wants_filter, false)
    }

    /// The lines: a ticket each, then what could not be read.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self
            .slot
            .error()
            .into_iter()
            .chain(self.refused.as_deref())
            .map(error_line)
            .collect();
        let Some(list) = self.slot.model() else {
            if out.is_empty() {
                out.push(ViewLine::plain("no tickets yet", Token::InkMuted));
            }
            return out;
        };
        let shown = ticket_rows(list, &self.query, &self.chips);
        if shown.is_empty() && !list.rows.is_empty() {
            out.push(ViewLine::plain(
                "No tickets match. Clear a filter to see more.",
                Token::InkMuted,
            ));
        }
        for (index, row) in shown.iter().enumerate() {
            let (mark, token) = match row.ready {
                Ready::Yes => ("+", Token::StatusDone),
                Ready::Wip => ("~", Token::StatusRunning),
                Ready::No => ("-", Token::InkMuted),
            };
            let silenced = row.work.ranking.as_ref().is_some_and(|rank| rank.silenced);
            let ink = |loud| if silenced { Token::InkMuted } else { loud };
            let mut spans = vec![
                Span::new(format!("{mark} "), ink(token)),
                Span::new(row.work.id.as_str(), ink(Token::InkBright)),
            ];
            if silenced {
                spans.push(Span::mark(Mark::Silenced, Token::InkMuted));
            }
            spans.push(Span::new(format!("  {}", row.work.title), ink(Token::Ink)));
            let epic = epic_text(row.work);
            if !epic.is_empty() {
                spans.push(Span::new(format!("  {epic}"), Token::InkMuted));
            }
            out.push(selected_at(
                ViewLine {
                    spans,
                    selected: false,
                },
                index == self.cursor,
            ));
        }
        out.extend(
            list.notes
                .iter()
                .map(|note| ViewLine::plain(note.as_str(), Token::StatusAttention)),
        );

        out
    }
}

impl Pane<Vec<ViewLine>> for WorklistPane {
    fn title(&self) -> String {
        "tickets".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(by) = delta(&name) {
            let len = self
                .slot
                .model()
                .map_or(0, |list| ticket_rows(list, &self.query, &self.chips).len());
            self.cursor = step(self.cursor, by, len);
        } else if let Some(chip) = Chip::ALL.into_iter().find(|chip| chip.key() == name) {
            self.toggle(chip);
        } else if name == "/" {
            self.wants_filter = true;
        } else if name == "s" {
            let kept = self.selected_key();
            let epic = self.slot.model().is_some_and(has_epic);
            self.query.sort = self.query.sort.next(epic);
            self.reselect(kept.as_deref());
        } else if name == "x" {
            self.call = self.silence_call();
        } else {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

/// Your pull requests and the ones asked of you, grouped by what to do about each.
#[derive(Debug, Default)]
pub struct PrsPane {
    mine: Slot<Prs>,
    asked: Slot<Prs>,
    reviews: bool,
    cursor: usize,
}

impl PrsPane {
    /// An empty pane; nothing shows until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the list of `kind` again. Returns whether anything to draw changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch, kind: PrKind) -> bool {
        let slot = match kind {
            PrKind::Prs => &mut self.mine,
            PrKind::Reviews => &mut self.asked,
        };
        let changed = slot.refresh(fetch, &ViewKey::Prs(kind));
        let len = self.count();
        self.cursor = step(self.cursor, 0, len);

        changed
    }

    /// The web address of PR `number` of `repo`, once a list naming it has been read.
    #[must_use]
    pub fn url_of(&self, repo: &str, number: u64) -> Option<&str> {
        [&self.mine, &self.asked]
            .into_iter()
            .filter_map(Slot::model)
            .flat_map(|list| &list.rows)
            .find(|row| row.number == number && row.repo.rsplit('/').next() == Some(repo))
            .map(|row| row.url.as_str())
    }

    const fn shown(&self) -> &Slot<Prs> {
        if self.reviews {
            &self.asked
        } else {
            &self.mine
        }
    }

    fn count(&self) -> usize {
        self.shown().model().map_or(0, |list| list.rows.len())
    }

    /// The lines: which list shows, then each stage with its PRs.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let (mine, asked) = if self.reviews {
            ("prs", "[reviews]")
        } else {
            ("[prs]", "reviews")
        };
        let mut out = vec![ViewLine::plain(format!("{mine} {asked}"), Token::InkMuted)];
        out.extend(self.shown().error().map(error_line));
        let Some(list) = self.shown().model() else {
            return out;
        };
        if list.rows.is_empty() {
            out.push(ViewLine::plain("no pull requests", Token::InkMuted));
        }
        let mut index = 0_usize;
        for section in sections(list) {
            out.push(ViewLine::plain(
                format!("{} ({})", section.stage.title(), section.rows.len()),
                Token::InkBright,
            ));
            for pr in section.rows {
                out.push(selected_at(
                    ViewLine {
                        spans: vec![
                            Span::new(format!("  {}#{}", pr.repo, pr.number), Token::InkMuted),
                            Span::new(format!(" {}", pr.title), Token::Ink),
                            Span::new(format!("  {}", pr.author), Token::InkMuted),
                        ],
                        selected: false,
                    },
                    index == self.cursor,
                ));
                index = index.saturating_add(1);
            }
        }

        out
    }
}

impl Pane<Vec<ViewLine>> for PrsPane {
    fn title(&self) -> String {
        "pull requests".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if let Some(by) = delta(&name) {
            self.cursor = step(self.cursor, by, self.count());
        } else if name == "tab" {
            self.reviews = !self.reviews;
            self.cursor = 0;
        } else {
            return KeyOutcome::Ignored;
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        self.lines()
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use crate::fetch::FetchError;

    use super::*;

    const WORKLIST: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.full.json");
    const RANKED: &str = include_str!("../../../proto/fixtures/gui/gui-worklist.ranked.json");
    const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");

    struct Served(Result<String, FetchError>);

    impl Fetch for Served {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            self.0.clone()
        }
    }

    fn served(body: &str) -> Served {
        Served(Ok(body.to_owned()))
    }

    fn press(pane: &mut impl Pane<Vec<ViewLine>>, names: &[&str]) {
        for name in names {
            pane.key(&Key {
                name: (*name).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn texts(lines: &[ViewLine]) -> Vec<String> {
        lines.iter().map(ViewLine::text).collect()
    }

    fn selected(lines: &[ViewLine]) -> Vec<usize> {
        lines
            .iter()
            .enumerate()
            .filter_map(|(index, line)| line.selected.then_some(index))
            .collect()
    }

    #[test]
    fn tickets_show_readiness_epic_and_unreadable_repos_and_the_cursor_stays_on_a_row() {
        let mut pane = WorklistPane::new();
        assert_eq!(texts(&pane.lines()), ["no tickets yet"]);

        assert!(pane.refresh(&served(WORKLIST)));
        press(&mut pane, &["j", "j", "j"]);

        assert_eq!(
            texts(&pane.lines()),
            ["+ 1  first", "~ 2  second  epic", "lib: not readable"]
        );
        assert_eq!(selected(&pane.lines()), [1]);
        assert_eq!(pane.refresh(&served(WORKLIST)), false);
    }

    #[test]
    fn a_filter_that_leaves_nothing_says_so_and_clearing_it_brings_the_rows_back() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        let all = texts(&pane.lines());

        pane.set_filter("nothing-like-this");

        assert_eq!(
            texts(&pane.lines()).first().map(String::as_str),
            Some("No tickets match. Clear a filter to see more.")
        );

        pane.set_filter("");

        assert_eq!(texts(&pane.lines()), all);
    }

    #[test]
    fn chip_keys_toggle_and_the_slash_asks_for_the_filter_once() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        press(&mut pane, &["2", "/"]);

        assert_eq!(pane.chips().map(|state| state.on), [false, true, false]);
        assert_eq!(
            [pane.take_filter_focus(), pane.take_filter_focus()],
            [true, false]
        );
    }

    #[test]
    fn x_asks_to_toggle_the_ticket_under_the_cursor() {
        let mut pane = WorklistPane::new();
        press(&mut pane, &["x"]);
        assert_eq!(pane.take_call(), None);

        pane.refresh(&served(WORKLIST));
        press(&mut pane, &["j", "x"]);

        assert_eq!(
            pane.take_call(),
            Some(silence_toggle_call("https://example.test/2"))
        );
        assert_eq!(pane.take_call(), None);
    }

    #[test]
    fn x_toggles_the_ticket_the_filter_leaves_under_the_cursor() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        pane.set_filter("second");

        press(&mut pane, &["x"]);

        assert_eq!(
            pane.take_call(),
            Some(silence_toggle_call("https://example.test/2"))
        );
    }

    #[test]
    fn a_silenced_ticket_is_marked_and_muted() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(RANKED));

        let marked: Vec<bool> = pane
            .lines()
            .iter()
            .map(|line| {
                let muted = line.spans.iter().all(|span| span.token == Token::InkMuted);
                let marked = line
                    .spans
                    .iter()
                    .any(|span| span.mark == Some(Mark::Silenced));
                assert_eq!(muted, marked, "{}", line.text());

                marked
            })
            .collect();

        assert_eq!(marked, [false, true, false]);
    }

    #[test]
    fn a_refused_toggle_shows_until_one_goes_through() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        pane.posted(Err("no obd socket".to_owned()));
        assert_eq!(texts(&pane.lines())[0], "! no obd socket");

        pane.posted(Ok(()));
        assert_eq!(texts(&pane.lines())[0], "+ 1  first");
    }

    #[test]
    fn the_sort_key_reorders_by_priority_and_the_cursor_follows_its_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        press(&mut pane, &["s", "s"]);

        assert_eq!(
            texts(&pane.lines())[..2],
            ["~ 2  second  epic", "+ 1  first"]
        );
        assert_eq!(selected(&pane.lines()), [1]);
    }

    #[test]
    fn prs_group_by_stage_and_tab_switches_to_the_reviews_list() {
        let mut pane = PrsPane::new();
        pane.refresh(&served(PRS), PrKind::Prs);

        assert_eq!(
            texts(&pane.lines()),
            [
                "[prs] reviews",
                "Ready to merge (1)",
                "  app#7 feat: x  dev",
                "Merge queue (1)",
                "  app#8 feat: x  dev"
            ]
        );
        press(&mut pane, &["j", "j", "j"]);
        assert_eq!(selected(&pane.lines()), [4]);

        press(&mut pane, &["tab"]);
        assert_eq!(texts(&pane.lines()), ["prs [reviews]"]);
        assert!(pane.refresh(
            &served(r#"{"kind":"reviews","at":1,"rows":[]}"#),
            PrKind::Reviews
        ));
        assert_eq!(texts(&pane.lines()), ["prs [reviews]", "no pull requests"]);
    }

    #[test]
    fn a_pr_address_is_found_under_the_repo_name_with_or_without_its_owner() {
        let mut pane = PrsPane::new();
        pane.refresh(
            &served(&PRS.replace(r#""repo": "app""#, r#""repo": "acme/app""#)),
            PrKind::Prs,
        );

        assert!(pane.url_of("app", 7).is_some());
        assert_eq!(pane.url_of("pp", 7), None);
    }

    #[test]
    fn a_failed_read_keeps_the_rows_under_an_error_line() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));
        let shown = texts(&pane.lines());

        pane.refresh(&Served(Err(FetchError::Unavailable("gone".to_owned()))));

        let mut expected = vec!["! server unavailable: gone".to_owned()];
        expected.extend(shown);
        assert_eq!(texts(&pane.lines()), expected);
    }
}
