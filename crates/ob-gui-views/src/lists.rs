//! The ticket and PR list panes of the orchestration tabs.

use std::collections::BTreeSet;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::{Prs, Worklist};
use ob_worklist::{SortState, age_since};

use crate::call::{ActionCall, silence_toggle_call};
use crate::fetch::Fetch;
use crate::key::{PrKind, ViewKey};
use crate::lines::{Span, ViewLine, error_line, step};
use crate::prs::sections;
use crate::slot::Slot;
use crate::work_table::{self, DEFAULT_SORT, WorkTable};
use crate::worklist::{
    Chip, ChipState, Query, Row, chip_states, row_key, selected_after, ticket_rows,
};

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

fn joined(row: ViewLine) -> ViewLine {
    let mut spans = Vec::new();
    for span in row.spans.into_iter().filter(|span| !span.text.is_empty()) {
        let gap = (!spans.is_empty()).then(|| Span::new("  ", span.token));
        let mark = span.mark.map(|mark| Span::mark(mark, Token::InkMuted));
        spans.extend(gap);
        spans.push(Span { mark: None, ..span });
        spans.extend(mark);
    }

    ViewLine {
        spans,
        selected: row.selected,
    }
}

/// Ranked by the server.
#[derive(Debug)]
pub struct WorklistPane {
    slot: Slot<Worklist>,
    query: Query,
    chips: BTreeSet<Chip>,
    cursor: usize,
    wants_filter: bool,
    call: Option<ActionCall>,
    refused: Option<String>,
    sort: SortState,
    now_ms: i64,
    wants_refresh: bool,
}

impl Default for WorklistPane {
    fn default() -> Self {
        Self {
            slot: Slot::default(),
            query: Query::default(),
            chips: BTreeSet::new(),
            cursor: 0,
            wants_filter: false,
            call: None,
            refused: None,
            sort: DEFAULT_SORT,
            now_ms: 0,
            wants_refresh: false,
        }
    }
}

impl WorklistPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Keeps the cursor on its ticket. Returns whether to redraw.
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

    pub const fn set_now(&mut self, now_ms: i64) {
        self.now_ms = now_ms;
    }

    pub const fn take_refresh(&mut self) -> bool {
        std::mem::replace(&mut self.wants_refresh, false)
    }

    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn sort_by(&mut self, column: &str) {
        let kept = self.selected_key();
        if let Some(list) = self.slot.model() {
            self.sort = work_table::head_sort(list, self.sort, column);
        }
        self.reselect(kept.as_deref());
    }

    fn shown<'model>(&self, list: &'model Worklist) -> Vec<Row<'model>> {
        let rows = ticket_rows(list, &self.query, &self.chips);

        work_table::sorted(list, &rows, self.sort)
    }

    fn silence_call(&self) -> Option<ActionCall> {
        let list = self.slot.model()?;
        let row = self.shown(list).get(self.cursor).map(|row| row.work)?;

        (!row.url.is_empty()).then(|| silence_toggle_call(&row.url))
    }

    fn selected_key(&self) -> Option<String> {
        let list = self.slot.model()?;

        self.shown(list)
            .get(self.cursor)
            .map(|row| row_key(row.work).to_owned())
    }

    fn reselect(&mut self, key: Option<&str>) {
        if let Some(list) = self.slot.model() {
            self.cursor = selected_after(&self.shown(list), key, self.cursor);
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

    #[must_use]
    pub fn table(&self) -> WorkTable {
        let mut table = WorkTable {
            above: self
                .slot
                .error()
                .into_iter()
                .chain(self.refused.as_deref())
                .map(error_line)
                .collect(),
            ..WorkTable::default()
        };
        let Some(list) = self.slot.model() else {
            if table.above.is_empty() {
                table
                    .below
                    .push(ViewLine::plain("loading tickets…", Token::InkMuted));
            }
            return table;
        };
        if let Some(read) = i64::try_from(list.at)
            .ok()
            .filter(|at| *at > 0 && self.now_ms > 0)
            .map(|at| age_since(at, self.now_ms))
            .filter(|read| !read.is_empty())
        {
            table.above.push(ViewLine::plain(
                format!("read {read} ago · r reads the boards again"),
                Token::InkMuted,
            ));
        }
        table.heads = work_table::heads(list, self.sort);
        table.rows = self
            .shown(list)
            .iter()
            .enumerate()
            .map(|(index, row)| {
                selected_at(
                    work_table::cells(list, row, self.now_ms),
                    index == self.cursor,
                )
            })
            .collect();
        if table.rows.is_empty() {
            let empty = if list.rows.is_empty() {
                "No tickets."
            } else {
                "No tickets match. Clear a filter to see more."
            };
            table.below.push(ViewLine::plain(empty, Token::InkMuted));
        }
        table.below.extend(
            list.notes
                .iter()
                .map(|note| ViewLine::plain(note.as_str(), Token::StatusAttention)),
        );

        table
    }

    /// A ticket each, then what could not be read.
    #[must_use]
    pub fn lines(&self) -> Vec<ViewLine> {
        let table = self.table();
        let rows = table.rows.into_iter().map(joined);

        table
            .above
            .into_iter()
            .chain(rows)
            .chain(table.below)
            .collect()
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
        } else if name == "x" {
            self.call = self.silence_call();
        } else if name == "r" {
            self.wants_refresh = true;
        } else if work_table::SORT_KEYS.contains(&name.as_str()) {
            let kept = self.selected_key();
            if let Some(list) = self.slot.model() {
                self.sort = work_table::key_sort(list, self.sort, &name);
            }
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

/// Grouped by what to do about each.
#[derive(Debug, Default)]
pub struct PrsPane {
    mine: Slot<Prs>,
    asked: Slot<Prs>,
    reviews: bool,
    cursor: usize,
}

impl PrsPane {
    /// Empty until the first [`refresh`](Self::refresh).
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether to redraw.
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

    /// None until a list naming the PR has been read.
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
    use rstest::rstest;

    use crate::fetch::FetchError;
    use crate::lines::Mark;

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
        assert_eq!(texts(&pane.lines()), ["loading tickets…"]);

        assert!(pane.refresh(&served(WORKLIST)));
        press(&mut pane, &["j", "j", "j"]);

        assert_eq!(
            texts(&pane.lines()),
            [
                "Can start  s1  1  first",
                "Working  P0  s1  2  second  epic",
                "lib: not readable"
            ]
        );
        assert_eq!(selected(&pane.lines()), [1]);
        assert_eq!(pane.refresh(&served(WORKLIST)), false);
    }

    fn listing(tickets: &[(&str, u8, Option<&str>, &str)]) -> Served {
        let rows: Vec<_> = tickets
            .iter()
            .map(|(id, priority, epic, updated)| {
                serde_json::json!({
                    "repo": "app",
                    "id": id,
                    "title": format!("title {id}"),
                    "url": format!("https://example.test/{id}"),
                    "status": "todo",
                    "labels": [],
                    "blockedBy": [],
                    "priority": priority,
                    "epicTitle": epic,
                    "updatedAt": updated,
                })
            })
            .collect();

        served(&serde_json::json!({ "at": 60_000, "rows": rows, "notes": [] }).to_string())
    }

    const MIXED: [(&str, u8, Option<&str>, &str); 3] = [
        ("2", 1, None, "2026-01-02T00:00:00Z"),
        ("10", 0, None, "2026-01-01T00:00:00Z"),
        ("1", 2, None, "2026-01-03T00:00:00Z"),
    ];

    fn ids(pane: &WorklistPane) -> Vec<String> {
        let table = pane.table();
        let at = table
            .heads
            .iter()
            .position(|head| head.id == "item")
            .expect("a ticket column");

        table
            .rows
            .iter()
            .map(|row| row.spans[at].text.clone())
            .collect()
    }

    fn sorted_head(pane: &WorklistPane) -> Vec<(&'static str, bool)> {
        pane.table()
            .heads
            .iter()
            .filter_map(|head| head.sorted.map(|desc| (head.id, desc)))
            .collect()
    }

    #[rstest]
    #[case::server_order(&[], ["2", "10", "1"], ("rank", false))]
    #[case::preset_skips_epic(&["s"], ["10", "2", "1"], ("priority", false))]
    #[case::second_preset(&["s", "s"], ["1", "2", "10"], ("item", false))]
    #[case::after_the_last_preset(&["s", "s", "s"], ["2", "10", "1"], ("rank", false))]
    #[case::column_right(&["]"], ["10", "2", "1"], ("priority", false))]
    #[case::column_left_wraps(&["<"], ["1", "2", "10"], ("updated", true))]
    #[case::reversed(&["]", "S"], ["1", "2", "10"], ("priority", true))]
    fn sort_keys_reorder_the_tickets(
        #[case] keys: &[&str],
        #[case] want: [&str; 3],
        #[case] head: (&str, bool),
    ) {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));

        press(&mut pane, keys);

        assert_eq!(ids(&pane), want);
        assert_eq!(sorted_head(&pane), [head]);
    }

    #[test]
    fn a_head_sorts_one_way_then_the_other_and_the_cursor_stays_on_its_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        press(&mut pane, &["j"]);

        pane.sort_by("updated");
        let newest = (ids(&pane), pane.cursor());
        pane.sort_by("updated");
        let oldest = (ids(&pane), pane.cursor());

        assert_eq!(newest, (vec!["1".into(), "2".into(), "10".into()], 2));
        assert_eq!(oldest, (vec!["10".into(), "2".into(), "1".into()], 0));
    }

    #[test]
    fn the_epic_column_shows_only_when_a_ticket_has_one() {
        let heads = |served: &Served| {
            let mut pane = WorklistPane::new();
            pane.refresh(served);

            pane.table()
                .heads
                .iter()
                .map(|head| head.label)
                .collect::<Vec<_>>()
        };

        let without = heads(&listing(&MIXED));
        let with = heads(&served(WORKLIST));

        assert_eq!(
            without,
            ["Status", "Priority", "Stream", "Ticket", "Title", "Updated"]
        );
        assert_eq!(
            with,
            [
                "Status", "Priority", "Stream", "Ticket", "Title", "Epic", "Updated"
            ]
        );
    }

    #[rstest]
    #[case::loading(None, "loading tickets…")]
    #[case::empty(Some(Ok(r#"{"at":0,"rows":[],"notes":[]}"#)), "No tickets.")]
    #[case::unreachable(Some(Err("no obd socket")), "! server unavailable: no obd socket")]
    fn a_list_with_no_rows_says_why(#[case] read: Option<Result<&str, &str>>, #[case] want: &str) {
        let mut pane = WorklistPane::new();
        if let Some(read) = read {
            pane.refresh(&Served(
                read.map(str::to_owned)
                    .map_err(|error| FetchError::Unavailable(error.to_owned())),
            ));
        }

        assert_eq!(texts(&pane.lines()), [want]);
    }

    #[test]
    fn r_asks_for_a_refresh_once_and_the_list_says_how_old_it_is() {
        let mut pane = WorklistPane::new();
        pane.refresh(&listing(&MIXED));
        pane.set_now(60_000 + 3 * 60_000);

        press(&mut pane, &["r"]);

        assert_eq!([pane.take_refresh(), pane.take_refresh()], [true, false]);
        assert_eq!(
            texts(&pane.lines()).first().map(String::as_str),
            Some("read 3m ago · r reads the boards again")
        );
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
        assert_eq!(texts(&pane.lines())[0], "Can start  s1  1  first");
    }

    #[test]
    fn the_sort_key_reorders_by_priority_and_the_cursor_follows_its_ticket() {
        let mut pane = WorklistPane::new();
        pane.refresh(&served(WORKLIST));

        press(&mut pane, &["s", "s"]);

        assert_eq!(
            texts(&pane.lines())[..2],
            [
                "Working  P0  s1  2  second  epic",
                "Can start  s1  1  first"
            ]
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
