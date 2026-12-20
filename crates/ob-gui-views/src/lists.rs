//! The list panes of the orchestration tabs: tickets, pull requests and the workspaces ready for local review.
//!
//! Each holds the last model that read well and a cursor over its rows, and builds [`ViewLine`]s for the shell to draw. The shell
//! calls `refresh` when a `changed` frame names the view.

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{Prs, Review, Worklist};

use crate::fetch::Fetch;
use crate::key::{PrKind, ViewKey};
use crate::lines::{Span, ViewLine, error_line, step};
use crate::prs::sections;
use crate::slot::Slot;
use crate::worklist::{Query, Ready, epic_text, has_epic, row_key, rows, selected_after};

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
    cursor: usize,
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

    fn selected_key(&self) -> Option<String> {
        let list = self.slot.model()?;

        rows(list, &self.query)
            .get(self.cursor)
            .map(|row| row_key(row.work).to_owned())
    }

    fn reselect(&mut self, key: Option<&str>) {
        if let Some(list) = self.slot.model() {
            self.cursor = selected_after(&rows(list, &self.query), key, self.cursor);
        }
    }

    /// The lines: a ticket each, then what could not be read.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let Some(list) = self.slot.model() else {
            if out.is_empty() {
                out.push(ViewLine::plain("no tickets yet", Token::MutedForeground));
            }
            return out;
        };
        for (index, row) in rows(list, &self.query).iter().enumerate() {
            let (mark, token) = match row.ready {
                Ready::Yes => ("+", Token::Success),
                Ready::Wip => ("~", Token::Info),
                Ready::No => ("-", Token::MutedForeground),
            };
            let mut spans = vec![
                Span::new(format!("{mark} "), token),
                Span::new(row.work.id.as_str(), Token::Accent),
                Span::new(format!("  {}", row.work.title), Token::Foreground),
            ];
            let epic = epic_text(row.work);
            if !epic.is_empty() {
                spans.push(Span::new(format!("  {epic}"), Token::MutedForeground));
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
                .map(|note| ViewLine::plain(note.as_str(), Token::Warning)),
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
                .map_or(0, |list| rows(list, &self.query).len());
            self.cursor = step(self.cursor, by, len);
        } else if name == "s" {
            let kept = self.selected_key();
            let epic = self.slot.model().is_some_and(has_epic);
            self.query.sort = self.query.sort.next(epic);
            self.reselect(kept.as_deref());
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
        let mut out = vec![ViewLine::plain(
            format!("{mine} {asked}"),
            Token::MutedForeground,
        )];
        out.extend(self.shown().error().map(error_line));
        let Some(list) = self.shown().model() else {
            return out;
        };
        if list.rows.is_empty() {
            out.push(ViewLine::plain("no pull requests", Token::MutedForeground));
        }
        let mut index = 0_usize;
        for section in sections(list) {
            out.push(ViewLine::plain(
                format!("{} ({})", section.stage.title(), section.rows.len()),
                Token::Accent,
            ));
            for pr in section.rows {
                out.push(selected_at(
                    ViewLine {
                        spans: vec![
                            Span::new(format!("  {}#{}", pr.repo, pr.number), Token::Info),
                            Span::new(format!(" {}", pr.title), Token::Foreground),
                            Span::new(format!("  {}", pr.author), Token::MutedForeground),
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

/// The workspaces whose work is ready for the user's review.
#[derive(Debug, Default)]
pub struct ReviewPane {
    slot: Slot<Review>,
    cursor: usize,
}

impl ReviewPane {
    /// An empty pane; nothing shows until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the list again. Returns whether anything to draw changed.
    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let changed = self.slot.refresh(fetch, &ViewKey::Review);
        let len = self.slot.model().map_or(0, |list| list.rows.len());
        self.cursor = step(self.cursor, 0, len);

        changed
    }

    /// The lines: a workspace each, with its summary and how many risky chunks it marked.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.slot.error().map(error_line).into_iter().collect();
        let Some(list) = self.slot.model() else {
            return out;
        };
        if list.rows.is_empty() {
            out.push(ViewLine::plain(
                "nothing waits on review",
                Token::MutedForeground,
            ));
        }
        for (index, row) in list.rows.iter().enumerate() {
            let mut spans = vec![
                Span::new(row.ws.as_str(), Token::Accent),
                Span::new(format!("  {}", row.summary), Token::Foreground),
            ];
            if !row.risks.is_empty() {
                spans.push(Span::new(
                    format!("  {} risky", row.risks.len()),
                    Token::Warning,
                ));
            }
            out.push(selected_at(
                ViewLine {
                    spans,
                    selected: false,
                },
                index == self.cursor,
            ));
        }

        out
    }
}

impl Pane<Vec<ViewLine>> for ReviewPane {
    fn title(&self) -> String {
        "local review".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let Some(by) = delta(&key_name(key)) else {
            return KeyOutcome::Ignored;
        };
        let len = self.slot.model().map_or(0, |list| list.rows.len());
        self.cursor = step(self.cursor, by, len);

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
    const PRS: &str = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");
    const REVIEW: &str = include_str!("../../../proto/fixtures/gui/gui-review.full.json");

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
    fn review_rows_count_their_risks_and_an_empty_list_says_so() {
        let mut pane = ReviewPane::new();
        pane.refresh(&served(REVIEW));
        assert_eq!(texts(&pane.lines()), ["ws1  ready  1 risky"]);
        assert_eq!(selected(&pane.lines()), [0]);

        pane.refresh(&served(r#"{"rows":[]}"#));
        assert_eq!(texts(&pane.lines()), ["nothing waits on review"]);
    }

    #[test]
    fn a_failed_read_keeps_the_rows_under_an_error_line() {
        let mut pane = ReviewPane::new();
        pane.refresh(&served(REVIEW));

        pane.refresh(&Served(Err(FetchError::Unavailable("gone".to_owned()))));

        assert_eq!(
            texts(&pane.lines()),
            ["! server unavailable: gone", "ws1  ready  1 risky"]
        );
    }
}
