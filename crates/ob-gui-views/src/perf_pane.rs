use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::Stats;
use ob_proto::gui::perf::Perf;

use crate::fetch::Fetch;
use crate::key::{PerfWindow, ViewKey};
use crate::lines::{ViewLine, error_line};
use crate::perf_history::History;
use crate::perf_procs::ProcTree;
use crate::perf_usage::{self, LimitRow};
use crate::slot::Slot;
use crate::stats::{StatLine, Which, idle, meter, reasons, table};
use crate::table::{Cell, Column, Kind, Row, Table, TableState, Value};

const BAR_CELLS: usize = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PerfView {
    #[default]
    Dashboard,
    Sessions,
    Usage,
    Machine,
    Procs,
    Checks,
    CheckRuns,
    Commands,
    Calls,
    Denials,
    Errors,
    Findings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewRow {
    pub view: PerfView,
    pub label: &'static str,
}

const fn row(view: PerfView, label: &'static str) -> ViewRow {
    ViewRow { view, label }
}

pub const GROUPS: [(&str, &[ViewRow]); 3] = [
    (
        "Where your time goes",
        &[
            row(PerfView::Dashboard, "Dashboard"),
            row(PerfView::Sessions, "Sessions"),
        ],
    ),
    (
        "What the machine is doing",
        &[
            row(PerfView::Usage, "Usage"),
            row(PerfView::Machine, "Machine"),
            row(PerfView::Procs, "Procs"),
        ],
    ),
    (
        "What's slow or broken",
        &[
            row(PerfView::Checks, "Checks"),
            row(PerfView::CheckRuns, "Check runs"),
            row(PerfView::Commands, "Commands"),
            row(PerfView::Calls, "Bash, REPL and tool calls"),
            row(PerfView::Denials, "Tool denials"),
            row(PerfView::Errors, "Errors"),
            row(PerfView::Findings, "Review findings"),
        ],
    ),
];

impl PerfView {
    #[must_use]
    pub fn label(self) -> &'static str {
        rows()
            .find(|row| row.view == self)
            .map_or("Perf", |row| row.label)
    }

    #[must_use]
    pub const fn windowed(self) -> bool {
        !matches!(
            self,
            Self::Machine | Self::Procs | Self::Checks | Self::Findings
        )
    }

    fn next(self) -> Self {
        rows()
            .skip_while(|row| row.view != self)
            .nth(1)
            .or_else(|| rows().next())
            .map_or(self, |row| row.view)
    }
}

fn rows() -> impl Iterator<Item = &'static ViewRow> {
    GROUPS.iter().flat_map(|(_, views)| views.iter())
}

pub const FINDINGS: [(Which, &str); 3] = [
    (Which::Sources, "Sources"),
    (Which::Reviewers, "Reviewers"),
    (Which::Categories, "Categories"),
];

const COLUMNS: [Column; 7] = [
    Column {
        title: "Name",
        kind: Kind::Text,
    },
    Column {
        title: "Findings",
        kind: Kind::Number,
    },
    Column {
        title: "Actioned",
        kind: Kind::Number,
    },
    Column {
        title: "Not",
        kind: Kind::Number,
    },
    Column {
        title: "Pending",
        kind: Kind::Number,
    },
    Column {
        title: "Noise",
        kind: Kind::Number,
    },
    Column {
        title: "Share",
        kind: Kind::Number,
    },
];

#[derive(Debug, Default)]
pub struct PerfPane {
    view: PerfView,
    window: PerfWindow,
    perf: Slot<Perf>,
    stats: Slot<Stats>,
    findings: usize,
    tables: [TableState; 3],
    history: [TableState; 3],
    usage: TableState,
    procs: ProcTree,
    reload: bool,
}

impl PerfPane {
    #[must_use]
    pub const fn view_shown(&self) -> PerfView {
        self.view
    }

    #[must_use]
    pub const fn window(&self) -> PerfWindow {
        self.window
    }

    #[must_use]
    pub const fn findings_tab(&self) -> usize {
        self.findings
    }

    #[must_use]
    pub const fn view_keys(&self) -> [ViewKey; 3] {
        [ViewKey::Perf(self.window), ViewKey::Stats, ViewKey::Procs]
    }

    pub const fn show(&mut self, view: PerfView) {
        self.view = view;
    }

    pub fn set_window(&mut self, window: PerfWindow) {
        if self.window != window {
            self.window = window;
            self.perf = Slot::new();
        }
    }

    pub const fn pick_findings(&mut self, tab: usize) {
        if tab < FINDINGS.len() {
            self.findings = tab;
        }
    }

    pub const fn reload(&mut self) {
        self.reload = true;
    }

    pub const fn take_reload(&mut self) -> bool {
        std::mem::replace(&mut self.reload, false)
    }

    #[must_use]
    pub fn all_open(&self) -> Option<bool> {
        (self.view == PerfView::Procs).then(|| self.procs.all_open())
    }

    pub fn toggle_all(&mut self) {
        self.procs.toggle_all();
    }

    pub fn select(&mut self, id: &str) {
        if self.view == PerfView::Procs {
            self.procs.click(id);
            return;
        }
        if let Some(state) = self.state_mut() {
            state.select(id);
        }
    }

    pub fn sort_by(&mut self, column: usize) {
        if self.view == PerfView::Procs {
            return;
        }
        let columns = self.columns();
        if let Some(state) = self.state_mut() {
            state.sort_by(columns, column);
        }
    }

    fn columns(&self) -> &'static [Column] {
        match History::of(self.view) {
            Some(list) => list.columns(),
            None if self.view == PerfView::Usage => &perf_usage::COLUMNS,
            None => &COLUMNS,
        }
    }

    fn state_mut(&mut self) -> Option<&mut TableState> {
        if let Some(list) = History::of(self.view) {
            self.history.get_mut(list.slot())
        } else if self.view == PerfView::Usage {
            Some(&mut self.usage)
        } else {
            self.tables.get_mut(self.findings)
        }
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        if *key == ViewKey::Procs {
            self.procs.refresh(fetch, key) && self.view == PerfView::Procs
        } else if *key == ViewKey::Stats {
            self.stats.refresh(fetch, key)
        } else {
            *key == ViewKey::Perf(self.window) && self.perf.refresh(fetch, key)
        }
    }

    #[must_use]
    pub fn table(&self) -> Option<Table> {
        if self.view == PerfView::Procs {
            return Some(self.procs.table());
        }
        if let Some(list) = History::of(self.view) {
            let rows = list.rows(self.perf.model()?);
            let state = self.history.get(list.slot())?;

            return Some(state.table(list.columns(), rows));
        }
        if self.view == PerfView::Usage {
            let rows = perf_usage::rows(self.perf.model()?);
            return Some(self.usage.table(&perf_usage::COLUMNS, rows));
        }
        if self.view != PerfView::Findings {
            return None;
        }
        let stats = self.stats.model()?;
        let (which, _) = FINDINGS.get(self.findings)?;
        let rows = table(stats, *which).iter().map(stat_row).collect();

        Some(self.tables.get(self.findings)?.table(&COLUMNS, rows))
    }

    #[must_use]
    pub fn notes(&self) -> Vec<ViewLine> {
        if self.view == PerfView::Procs {
            return self.procs.notes();
        }
        let (error, waiting) = if self.view == PerfView::Findings {
            (self.stats.error(), self.stats.model().is_none())
        } else {
            (self.perf.error(), self.perf.model().is_none())
        };
        let problem = self
            .perf
            .model()
            .filter(|_| self.view != PerfView::Findings)
            .and_then(|perf| perf.problem.as_deref());
        let mut out: Vec<ViewLine> = error.into_iter().chain(problem).map(error_line).collect();
        let empty = match History::of(self.view) {
            Some(list) => self
                .table()
                .is_some_and(|table| table.rows.is_empty())
                .then_some(list.empty()),
            None if self.view == PerfView::Findings => {
                (waiting && out.is_empty()).then_some("no stats yet")
            }
            None if self.view == PerfView::Usage => self
                .perf
                .model()
                .is_some_and(|perf| perf.usage.is_empty() && out.is_empty())
                .then_some("no samples yet. The server records every perf.usage-interval-seconds"),
            None => Some("not in the window yet: see ob perf"),
        };
        if let Some(text) = empty {
            out.push(ViewLine::plain(text, Token::InkMuted));
        }

        out
    }

    #[must_use]
    pub fn limits(&self) -> Vec<LimitRow> {
        self.perf
            .model()
            .filter(|_| self.view == PerfView::Usage)
            .map_or_else(Vec::new, perf_usage::limits)
    }

    #[must_use]
    pub fn footer(&self) -> Vec<ViewLine> {
        if self.view == PerfView::Procs {
            return self.procs.footer();
        }
        if let Some(list) = History::of(self.view) {
            let picked = self
                .table()
                .and_then(|table| table.rows.into_iter().nth(table.selected?));

            return picked
                .zip(self.perf.model())
                .map_or_else(Vec::new, |(row, perf)| list.detail(perf, &row.id));
        }
        let Some(stats) = self
            .stats
            .model()
            .filter(|_| self.view == PerfView::Findings)
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let given = reasons(stats);
        if !given.is_empty() {
            out.push(ViewLine::plain("not actioned because", Token::InkMuted));
            out.extend(given.iter().map(|row| {
                ViewLine::plain(
                    format!("{:>6}  {}", row.count, clean(&row.reason)),
                    Token::Ink,
                )
            }));
        }
        let idle_rows = idle(stats);
        if !idle_rows.is_empty() {
            out.push(ViewLine::plain(
                format!("idle {} days or more", stats.idle_days),
                Token::InkMuted,
            ));
            out.extend(idle_rows.iter().map(|row| {
                ViewLine::plain(
                    format!("{:>6}d  {}", row.idle_days, clean(&row.ws)),
                    Token::StatusAttention,
                )
            }));
        }

        out
    }
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

fn count(value: u64, token: Token) -> Cell {
    Cell {
        value: Some(Value::Number(value)),
        text: value.to_string(),
        token,
    }
}

fn share(pct: Option<u8>, text: String, token: Token) -> Cell {
    Cell {
        value: pct.map(|pct| Value::Number(pct.into())),
        text,
        token,
    }
}

fn pct(value: Option<u8>) -> String {
    value.map_or_else(|| "-".to_owned(), |share| format!("{share}%"))
}

fn stat_row(line: &StatLine<'_>) -> Row {
    let row = line.row;
    let key = clean(&row.key);
    let filled = meter(row.actioned, row.decided, BAR_CELLS);
    let bar = format!(
        "{}{} {}",
        "#".repeat(filled),
        ".".repeat(BAR_CELLS.saturating_sub(filled)),
        pct(line.actioned_pct)
    );

    Row {
        id: key.clone(),
        cells: vec![
            Cell {
                value: Some(Value::Text(key.clone())),
                text: key,
                token: Token::Ink,
            },
            count(row.findings, Token::InkMuted),
            count(row.actioned, Token::InkMuted),
            count(row.not_actioned, Token::InkMuted),
            count(row.pending, Token::InkMuted),
            share(line.noise_pct, pct(line.noise_pct), Token::StatusAttention),
            share(line.actioned_pct, bar, Token::StatusDone),
        ],
    }
}

impl Pane<Vec<ViewLine>> for PerfPane {
    fn title(&self) -> String {
        "perf".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.view == PerfView::Procs && self.procs.key(key) == KeyOutcome::Consumed {
            return KeyOutcome::Consumed;
        }
        match key_name(key).as_str() {
            " " | "t" => {}
            "v" => self.view = self.view.next(),
            "w" => {
                if self.view.windowed() {
                    self.set_window(self.window.next());
                }
            }
            "r" => self.reload(),
            "tab" => {
                self.findings = self
                    .findings
                    .saturating_add(1)
                    .checked_rem(FINDINGS.len())
                    .unwrap_or_default();
            }
            _ if self.view == PerfView::Procs => return KeyOutcome::Ignored,
            _ => {
                let shown = self
                    .table()
                    .unwrap_or_else(|| TableState::default().table(self.columns(), Vec::new()));
                return self
                    .state_mut()
                    .map_or(KeyOutcome::Ignored, |state| state.key(key, &shown));
            }
        }

        KeyOutcome::Consumed
    }

    fn view(&mut self) -> Vec<ViewLine> {
        let mut out = self.notes();
        if let Some(table) = self.table() {
            out.extend(table.rows.iter().enumerate().map(|(at, row)| {
                let mut line = ViewLine::plain(
                    row.cells
                        .iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<Vec<_>>()
                        .join("  "),
                    Token::Ink,
                );
                line.selected = table.selected == Some(at);
                line
            }));
        }
        out.extend(
            self.limits()
                .into_iter()
                .map(|row| ViewLine::plain(format!("{}  {}", row.label, row.text), Token::Ink)),
        );
        out.extend(self.footer());

        out
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::fetch::FetchError;

    const STATS: &str = include_str!("../../../proto/fixtures/gui/gui-stats.full.json");

    struct Script(RefCell<Vec<String>>);

    impl Fetch for Script {
        fn get(&self, path: &str) -> Result<String, FetchError> {
            self.0.borrow_mut().push(path.to_owned());
            Ok(STATS.to_owned())
        }
    }

    fn press(pane: &mut PerfPane, name: &str) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        assert_eq!(pane.key(&key), KeyOutcome::Consumed, "{name}");
    }

    #[test]
    fn the_next_view_key_walks_the_list_and_wraps() {
        let mut pane = PerfPane::default();
        let mut seen = Vec::new();

        for _ in 0..13 {
            seen.push(pane.view_shown().label());
            press(&mut pane, "v");
        }

        assert_eq!(
            seen,
            [
                "Dashboard",
                "Sessions",
                "Usage",
                "Machine",
                "Procs",
                "Checks",
                "Check runs",
                "Commands",
                "Bash, REPL and tool calls",
                "Tool denials",
                "Errors",
                "Review findings",
                "Dashboard",
            ]
        );
    }

    #[test]
    fn the_window_key_changes_what_is_read_only_on_a_windowed_view() {
        let mut pane = PerfPane::default();
        let path = |pane: &PerfPane| pane.view_keys()[0].path();

        let first = path(&pane);
        press(&mut pane, "w");
        let next = path(&pane);
        pane.show(PerfView::Machine);
        press(&mut pane, "w");

        assert_eq!(
            (first.as_str(), next.as_str(), path(&pane).as_str()),
            ("/view/perf/24h", "/view/perf/7d", "/view/perf/7d")
        );
    }

    #[test]
    fn a_read_of_a_window_no_longer_picked_is_dropped() {
        let mut pane = PerfPane::default();
        let fetch = Script(RefCell::default());

        let changed = pane.refresh(&fetch, &ViewKey::Perf(PerfWindow::Hour));

        assert_eq!((changed, fetch.0.borrow().len()), (false, 0));
    }

    #[test]
    fn the_reload_key_asks_once() {
        let mut pane = PerfPane::default();

        press(&mut pane, "r");

        assert_eq!((pane.take_reload(), pane.take_reload()), (true, false));
    }

    #[test]
    fn the_usage_view_sorts_by_number_and_shows_the_limits() {
        const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");
        struct Read;
        impl Fetch for Read {
            fn get(&self, _: &str) -> Result<String, FetchError> {
                Ok(PERF.to_owned())
            }
        }
        let mut pane = PerfPane::default();
        pane.show(PerfView::Usage);
        pane.refresh(&Read, &ViewKey::Perf(pane.window()));
        let order = |pane: &PerfPane| {
            pane.table().map_or_else(Vec::new, |table| {
                table.rows.iter().map(|row| row.id.clone()).collect()
            })
        };

        let first = order(&pane);
        press(&mut pane, "w");
        let windowed = pane.view_keys()[0].path();
        assert_eq!(windowed, "/view/perf/7d");
        pane.set_window(PerfWindow::default());
        pane.refresh(&Read, &ViewKey::Perf(pane.window()));
        pane.sort_by(1);
        pane.sort_by(1);

        assert_eq!(
            (first, order(&pane), pane.limits().len(), pane.notes()),
            (
                vec!["heavy".to_owned(), "light".to_owned()],
                vec!["light".to_owned(), "heavy".to_owned()],
                2,
                Vec::new()
            )
        );
    }

    #[test]
    fn the_usage_view_claims_no_samples_only_after_a_read() {
        let mut pane = PerfPane::default();

        pane.show(PerfView::Usage);

        assert_eq!(pane.notes(), []);
    }

    #[test]
    fn the_usage_view_shows_a_read_problem_without_claiming_no_samples() {
        struct Failed(String);
        impl Fetch for Failed {
            fn get(&self, _: &str) -> Result<String, FetchError> {
                Ok(self.0.clone())
            }
        }
        let mut perf: serde_json::Value = serde_json::from_str(include_str!(
            "../../../proto/fixtures/gui/gui-perf.full.json"
        ))
        .unwrap();
        perf["usage"] = serde_json::json!([]);
        perf["problem"] = serde_json::json!("usage.json is unreadable");
        let mut pane = PerfPane::default();
        pane.show(PerfView::Usage);

        pane.refresh(&Failed(perf.to_string()), &ViewKey::Perf(pane.window()));

        let notes: Vec<String> = pane.notes().iter().map(ViewLine::text).collect();
        assert_eq!(notes, ["! usage.json is unreadable"]);
    }

    #[test]
    fn the_findings_view_keeps_its_selection_when_read_again() {
        let mut pane = PerfPane::default();
        let fetch = Script(RefCell::default());
        pane.show(PerfView::Findings);
        pane.refresh(&fetch, &ViewKey::Stats);
        press(&mut pane, "j");
        press(&mut pane, "j");
        let picked = pane.table().and_then(|table| table.selected);

        pane.refresh(&fetch, &ViewKey::Stats);

        assert_eq!(
            (picked, pane.table().and_then(|table| table.selected)),
            (Some(1), Some(1))
        );
    }

    #[test]
    fn sort_keys_on_procs_are_left_alone() {
        let mut pane = PerfPane::default();
        pane.show(PerfView::Procs);

        for name in ["<", ">", "S"] {
            let key = Key {
                name: name.to_owned(),
                modifiers: Modifiers::NONE,
            };
            assert_eq!(pane.key(&key), KeyOutcome::Ignored, "{name}");
        }
    }
}
