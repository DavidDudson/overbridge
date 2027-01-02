use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::Labels;
use ob_proto::gui::Stats;
use ob_proto::gui::checks::Checks;
use ob_proto::gui::perf::{MAX_ROWS, Perf, PerfChip, PerfMarks};

use crate::fetch::Fetch;
use crate::key::{PerfWindow, ViewKey};
use crate::labels::{named, titled};
use crate::lines::{ViewLine, error_line};
use crate::perf_cards::Cards;
use crate::perf_checks::PerfChecks;
use crate::perf_dashboard::{Dashboard, Opens, dashboard};
use crate::perf_flow::{self, FlowPanel};
use crate::perf_history::History;
use crate::perf_machine::{self, MachinePanel};
use crate::perf_narrow::{
    NO_MATCH, Narrow, PROBLEM, Toolbar, chips_of, has_problems, has_text_filter,
};
use crate::perf_overbridge;
use crate::perf_procs::ProcTree;
use crate::perf_runs::{self, Slow};
use crate::perf_sessions::SessionsBy;
use crate::perf_trends::{self, ReachPanel, TrendRow, TurnsPer};
use crate::perf_usage::{self, LimitRow};
use crate::slot::Slot;
use crate::stats::{StatLine, Which, idle, meter, reasons, table};
use crate::table::{Cell, Column, Kind, Row, Table, TableState, Value};

const BAR_CELLS: usize = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum PerfView {
    #[default]
    Dashboard,
    Sessions,
    Stages,
    Cycles,
    Prs,
    Usage,
    Tokens,
    Skills,
    Reclaimed,
    Idle,
    Machine,
    Spawns,
    Obd,
    Routes,
    CliCommands,
    Trends,
    Procs,
    Controls,
    Picks,
    CostTotals,
    Checks,
    QueueHours,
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

pub const GROUPS: [(&str, &[ViewRow]); 4] = [
    (
        "Time",
        &[
            row(PerfView::Dashboard, "Dashboard"),
            row(PerfView::Sessions, "Sessions"),
            row(PerfView::Stages, "Lifecycle stages"),
            row(PerfView::Cycles, "Cycle time"),
            row(PerfView::Trends, "Trends"),
            row(PerfView::Prs, "PRs"),
        ],
    ),
    (
        "Resources",
        &[
            row(PerfView::Usage, "Usage"),
            row(PerfView::Tokens, "Tokens"),
            row(PerfView::CostTotals, "Cost totals"),
            row(PerfView::Skills, "Skills"),
            row(PerfView::Reclaimed, "Reclaimed"),
            row(PerfView::Idle, "Idle claims"),
            row(PerfView::Machine, "Machine"),
            row(PerfView::Spawns, "Spawns"),
            row(PerfView::Procs, "Procs"),
            row(PerfView::Controls, "Button use"),
            row(PerfView::Picks, "Recommended picks"),
        ],
    ),
    (
        "Failures and latency",
        &[
            row(PerfView::Checks, "Checks"),
            row(PerfView::QueueHours, "Queue by hour"),
            row(PerfView::CheckRuns, "Check runs"),
            row(PerfView::Commands, "Commands"),
            row(PerfView::Calls, "Bash, REPL and tool calls"),
            row(PerfView::Denials, "Tool denials"),
            row(PerfView::Errors, "Errors"),
            row(PerfView::Findings, "Review findings"),
        ],
    ),
    (
        "overbridge",
        &[
            row(PerfView::Obd, "obd process"),
            row(PerfView::Routes, "obd requests"),
            row(PerfView::CliCommands, "CLI commands"),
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
            Self::Procs | Self::Checks | Self::Findings | Self::Idle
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

const COLUMNS: [Column; 9] = [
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
        title: "Not actioned",
        kind: Kind::Number,
    },
    Column {
        title: "Left for you",
        kind: Kind::Number,
    },
    Column {
        title: "Overlap drops",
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
    section: usize,
    by: SessionsBy,
    trends_by_repo: bool,
    hidden_stages: BTreeSet<String>,
    graph_repo: Option<String>,
    graph_stage: Option<String>,
    turns_per: TurnsPer,
    narrow: Narrow,
    focus_filter: bool,
    tables: BTreeMap<(PerfView, usize), TableState>,
    procs: ProcTree,
    reload: bool,
    checks: PerfChecks,
    runs: Slot<Checks>,
    slow: Slow,
    labels: Labels,
    /// The shown view asks for a read the tab has not made.
    /// The table as last built; anything that changes what it shows clears it.
    built: OnceCell<Option<Rc<Table>>>,
}

struct Sheet {
    columns: &'static [Column],
    rows: Vec<(Row, PerfMarks)>,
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
    pub fn view_keys(&self) -> [ViewKey; 5] {
        [
            ViewKey::Perf(self.window),
            ViewKey::Stats,
            ViewKey::Procs,
            ViewKey::Checks,
            self.runs_key(),
        ]
    }

    /// Where the daemon serves the finished checks of the picked window.
    #[must_use]
    pub fn runs_key(&self) -> ViewKey {
        ViewKey::CheckViews(format!("runs/{}", self.window.name()))
    }

    #[must_use]
    pub const fn checks(&self) -> &PerfChecks {
        &self.checks
    }

    pub fn checks_mut(&mut self) -> &mut PerfChecks {
        self.stale();
        &mut self.checks
    }

    pub fn show(&mut self, view: PerfView) {
        self.stale();
        if view != self.view {
            self.clear_filters();
        }
        self.view = view;
    }

    /// Shows a card's table, sorted by the card's measure, largest first.
    pub fn open(&mut self, opens: Opens) {
        self.show(opens.view);
        if opens.view == PerfView::Sessions {
            self.group_sessions(SessionsBy::Workspace);
        }
        let columns = self.columns();
        if let Some(at) = columns.iter().position(|found| found.title == opens.column) {
            self.state().sort_descending(at);
        }
    }

    pub fn set_window(&mut self, window: PerfWindow) {
        if self.window != window {
            self.stale();
            self.window = window;
            self.perf = Slot::new();
            self.runs = Slot::new();
        }
    }

    pub fn pick_findings(&mut self, tab: usize) {
        if tab < FINDINGS.len() {
            self.stale();
            self.findings = tab;
        }
    }

    #[must_use]
    pub const fn sessions_by(&self) -> SessionsBy {
        self.by
    }

    pub fn group_sessions(&mut self, by: SessionsBy) {
        if by != self.by {
            self.clear_filters();
        }
        self.by = by;
    }

    fn regroup(&mut self) {
        match self.view {
            PerfView::Sessions => self.group_sessions(self.by.other()),
            PerfView::Trends => self.split_trends(!self.trends_by_repo),
            PerfView::Dashboard
            | PerfView::Stages
            | PerfView::Cycles
            | PerfView::Prs
            | PerfView::Usage
            | PerfView::Tokens
            | PerfView::Skills
            | PerfView::Reclaimed
            | PerfView::Idle
            | PerfView::Machine
            | PerfView::Spawns
            | PerfView::Obd
            | PerfView::Routes
            | PerfView::CliCommands
            | PerfView::Procs
            | PerfView::Controls
            | PerfView::Picks
            | PerfView::Checks
            | PerfView::QueueHours
            | PerfView::CostTotals
            | PerfView::CheckRuns
            | PerfView::Commands
            | PerfView::Calls
            | PerfView::Denials
            | PerfView::Errors
            | PerfView::Findings => {}
        }
    }

    #[must_use]
    pub const fn trends_by_repo(&self) -> bool {
        self.trends_by_repo
    }

    pub const fn split_trends(&mut self, by_repo: bool) {
        self.trends_by_repo = by_repo;
    }

    /// Hides a stage's time-to-reach graph, or shows it again.
    pub fn toggle_stage(&mut self, stage: &str) {
        if !self.hidden_stages.remove(stage) {
            self.hidden_stages.insert(stage.to_owned());
        }
    }

    /// The graph above the Cycle time, Lifecycle stages and Spawns tables.
    #[must_use]
    pub fn flow(&self) -> Option<FlowPanel> {
        let repo = self.graph_repo.as_deref();
        let perf = self.perf.model()?;

        if self.view == PerfView::Cycles {
            return perf_flow::cycles(perf, repo);
        }
        if self.view == PerfView::Spawns {
            return perf_flow::spawns(perf);
        }
        (self.view == PerfView::Stages)
            .then(|| perf_flow::stages(perf, repo, self.graph_stage.as_deref()))
            .flatten()
    }

    pub fn pick_graph_repo(&mut self, repo: Option<String>) {
        self.graph_repo = repo;
    }

    pub fn pick_graph_stage(&mut self, stage: Option<String>) {
        self.graph_stage = stage;
    }

    /// The time to reach each stage, over all repos only.
    #[must_use]
    pub fn reach(&self) -> Option<ReachPanel> {
        self.perf
            .model()
            .filter(|_| self.view == PerfView::Trends && !self.trends_by_repo)
            .and_then(|perf| perf_trends::reach(perf, &self.hidden_stages))
    }

    #[must_use]
    pub const fn turns_per_workspace(&self) -> bool {
        matches!(self.turns_per, TurnsPer::Workspace)
    }

    pub const fn pick_turns_per(&mut self, workspace: bool) {
        self.turns_per = if workspace {
            TurnsPer::Workspace
        } else {
            TurnsPer::Pr
        };
    }

    #[must_use]
    pub fn trends(&self) -> Option<Vec<TrendRow>> {
        self.perf
            .model()
            .filter(|_| self.view == PerfView::Trends)
            .and_then(|perf| perf_trends::panel(perf, self.trends_by_repo, self.turns_per))
    }

    pub fn set_filter(&mut self, query: &str) {
        query.clone_into(&mut self.narrow.query);
        self.narrowed();
    }

    pub fn toggle_problems(&mut self) {
        if has_problems(self.view, self.by) {
            self.narrow.problems = !self.narrow.problems;
            self.narrowed();
        }
    }

    pub fn toggle_chip(&mut self, chip: PerfChip) {
        self.narrow.toggle(chip);
        self.narrowed();
    }

    pub fn clear_filters(&mut self) {
        self.narrow = Narrow::default();
        self.narrowed();
    }

    /// Whether the filter field should take the keyboard.
    pub const fn take_filter_focus(&mut self) -> bool {
        std::mem::replace(&mut self.focus_filter, false)
    }

    /// The typed filter, which the field shows.
    #[must_use]
    pub fn filter(&self) -> &str {
        &self.narrow.query
    }

    fn narrowed(&mut self) {
        self.stale();
        self.procs.narrow.clone_from(&self.narrow);
        self.checks.narrow.clone_from(&self.narrow);
    }

    /// The controls of the shown view's filter, where it lists rows.
    #[must_use]
    pub fn toolbar(&self) -> Option<Toolbar> {
        if !has_text_filter(self.view) {
            return None;
        }
        let offered = chips_of(self.view, self.by);
        let (problems, shown, held, chips) = if self.view == PerfView::Procs {
            let (problems, shown, held) = self.procs.counts();
            (problems, shown, held, Vec::new())
        } else {
            let rows = if self.view == PerfView::Checks {
                self.checks.rows()
            } else {
                self.sheet().map_or_else(Vec::new, |sheet| sheet.rows)
            };
            let problems = rows
                .iter()
                .filter(|(_, marks)| marks.problem.is_some())
                .count();
            let chips = offered
                .iter()
                .map(|chip| {
                    let count = rows
                        .iter()
                        .filter(|(_, marks)| marks.chips.contains(chip))
                        .count();
                    (*chip, count, self.narrow.picked(*chip))
                })
                .collect();
            let held = rows.len();
            let shown = self.table().map_or(0, |table| table.rows.len());

            (problems, shown, held, chips)
        };

        Some(Toolbar {
            query: self.narrow.query.clone(),
            problems: has_problems(self.view, self.by).then_some((problems, self.narrow.problems)),
            chips,
            shown: self.narrow.is_on().then_some((shown, held)),
        })
    }

    /// The rows of a view in the Failures and latency group that stand out.
    #[must_use]
    pub fn problem_count(&self, view: PerfView) -> usize {
        if view == PerfView::CheckRuns {
            return self
                .run_rows()
                .iter()
                .filter(|(_, marks)| marks.problem.is_some())
                .count();
        }
        if view == PerfView::Checks {
            let rows = self.checks.rows();
            return rows
                .iter()
                .filter(|(_, marks)| marks.problem.is_some())
                .count();
        }
        let Some(perf) = self.perf.model() else {
            return 0;
        };
        let count = |marks: &mut dyn Iterator<Item = &PerfMarks>| {
            marks.filter(|marks| marks.problem.is_some()).count()
        };

        match view {
            PerfView::Commands => count(&mut perf.commands.iter().map(|row| &row.marks)),
            PerfView::Calls => count(&mut perf.calls.iter().map(|row| &row.marks)),
            PerfView::Denials => count(&mut perf.denials.iter().map(|row| &row.marks)),
            PerfView::Errors => count(&mut perf.errors.iter().map(|row| &row.marks)),
            PerfView::Dashboard
            | PerfView::Sessions
            | PerfView::Usage
            | PerfView::Machine
            | PerfView::Spawns
            | PerfView::Obd
            | PerfView::Routes
            | PerfView::CliCommands
            | PerfView::Trends
            | PerfView::Procs
            | PerfView::Controls
            | PerfView::Picks
            | PerfView::Checks
            | PerfView::CheckRuns
            | PerfView::Stages
            | PerfView::Cycles
            | PerfView::Prs
            | PerfView::Tokens
            | PerfView::Skills
            | PerfView::Reclaimed
            | PerfView::Idle
            | PerfView::QueueHours
            | PerfView::CostTotals
            | PerfView::Findings => 0,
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
        self.stale();
        self.procs.toggle_all();
    }

    pub fn select(&mut self, id: &str) {
        self.stale();
        if self.view == PerfView::Procs {
            self.procs.click(id);
            return;
        }
        if self.view == PerfView::Checks {
            self.checks.select(id);
        } else {
            self.state().select(id);
        }
    }

    pub fn sort_by(&mut self, column: usize) {
        if self.view == PerfView::Procs {
            return;
        }
        if self.view == PerfView::Checks {
            self.checks_mut().sort_by(column);
        } else {
            let columns = self.columns();
            self.state().sort_by(&columns, column);
        }
    }

    fn slot(&self) -> (PerfView, usize) {
        let tab = if self.view == PerfView::Sessions {
            usize::from(self.by == SessionsBy::Repo)
        } else if self.view == PerfView::Findings {
            self.findings
        } else {
            0
        };

        (self.view, tab)
    }

    fn columns(&self) -> Vec<Column> {
        if let Some(list) = Cards::of(self.view) {
            return self.with_problem(list.columns());
        }
        let columns: &[Column] = History::of(self.view).map_or_else(
            || match self.view {
                PerfView::Sessions => self.by.columns(),
                PerfView::Usage => perf_usage::columns(self.perf.model()),
                PerfView::Dashboard
                | PerfView::Machine
                | PerfView::Spawns
                | PerfView::Obd
                | PerfView::Routes
                | PerfView::CliCommands
                | PerfView::Trends
                | PerfView::Procs
                | PerfView::Controls
                | PerfView::Picks
                | PerfView::Checks
                | PerfView::Commands
                | PerfView::Calls
                | PerfView::Denials
                | PerfView::Errors
                | PerfView::Stages
                | PerfView::Cycles
                | PerfView::Prs
                | PerfView::Tokens
                | PerfView::Skills
                | PerfView::Reclaimed
                | PerfView::Idle
                | PerfView::QueueHours
                | PerfView::CostTotals
                | PerfView::Findings => &COLUMNS,
                PerfView::CheckRuns => &perf_runs::COLUMNS,
            },
            History::columns,
        );

        self.with_problem(columns)
    }

    fn with_problem(&self, columns: &[Column]) -> Vec<Column> {
        columns
            .iter()
            .copied()
            .chain(has_problems(self.view, self.by).then_some(PROBLEM))
            .collect()
    }

    fn stale(&mut self) {
        self.built.take();
    }

    fn state(&mut self) -> &mut TableState {
        self.stale();
        self.tables.entry(self.slot()).or_default()
    }

    fn step_slow(&mut self) {
        if self.view == PerfView::CheckRuns {
            self.stale();
            self.slow = self.slow.next();
        }
    }

    fn run_rows(&self) -> Vec<(Row, PerfMarks)> {
        self.runs
            .model()
            .map_or_else(Vec::new, |model| perf_runs::rows(model, self.slow))
    }

    /// Returns whether to redraw.
    pub fn set_labels(&mut self, labels: Labels) -> bool {
        if self.labels == labels {
            return false;
        }
        self.stale();
        self.checks.labels.clone_from(&labels);
        self.labels = labels;

        true
    }

    fn sheet(&self) -> Option<Sheet> {
        let Sheet { columns, rows } = self.named_sheet()?;
        let rows = rows
            .into_iter()
            .map(|(row, marks)| (titled(columns, row, &self.labels), marks))
            .collect();

        Some(Sheet { columns, rows })
    }

    fn named_sheet(&self) -> Option<Sheet> {
        if self.view == PerfView::CheckRuns {
            return Some(Sheet {
                columns: &perf_runs::COLUMNS,
                rows: perf_runs::rows(self.runs.model()?, self.slow),
            });
        }
        if let Some(list) = Cards::of(self.view) {
            return Some(Sheet {
                columns: list.columns(),
                rows: list
                    .rows(self.perf.model()?)
                    .into_iter()
                    .map(|row| (row, PerfMarks::default()))
                    .collect(),
            });
        }
        if let Some(list) = History::of(self.view) {
            return Some(Sheet {
                columns: list.columns(),
                rows: list.rows(self.perf.model()?),
            });
        }
        if self.view == PerfView::Sessions {
            return Some(Sheet {
                columns: self.by.columns(),
                rows: self.by.rows(self.perf.model()?),
            });
        }
        if self.view == PerfView::Usage {
            return Some(Sheet {
                columns: perf_usage::columns(self.perf.model()),
                rows: perf_usage::rows(self.perf.model()?),
            });
        }
        if self.view != PerfView::Findings {
            return None;
        }
        let stats = self.stats.model()?;
        let (which, _) = FINDINGS.get(self.findings)?;

        Some(Sheet {
            columns: &COLUMNS,
            rows: table(stats, *which)
                .iter()
                .map(|line| (stat_row(line), PerfMarks::default()))
                .collect(),
        })
    }

    #[must_use]
    pub fn dashboard(&self) -> Option<Dashboard> {
        if self.view != PerfView::Dashboard {
            return None;
        }

        self.perf.model().map(|perf| dashboard(perf, &self.labels))
    }

    #[must_use]
    pub fn section(&self) -> usize {
        let count = self.dashboard().map_or(0, |found| found.sections.len());

        self.section.min(count.saturating_sub(1))
    }

    fn dashboard_key(&mut self, name: &str) -> bool {
        self.stale();
        let at = self.section();
        match name {
            "j" | "down" => self.section = at.saturating_add(1),
            "k" | "up" => self.section = at.saturating_sub(1),
            "g" => self.section = 0,
            "G" => self.section = usize::MAX,
            "enter" => {
                if let Some(view) = self
                    .dashboard()
                    .and_then(|found| found.sections.get(at).and_then(|section| section.opens))
                {
                    self.open(view);
                }
            }
            _ => return false,
        }

        true
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch, key: &ViewKey) -> bool {
        self.stale();
        if *key == ViewKey::Procs {
            self.procs.refresh(fetch, key) && self.view == PerfView::Procs
        } else if *key == ViewKey::Checks {
            self.checks.refresh(fetch, key)
        } else if *key == self.runs_key() {
            self.runs.refresh(fetch, key)
        } else if *key == ViewKey::Stats {
            self.stats.refresh(fetch, key)
        } else {
            *key == ViewKey::Perf(self.window) && self.perf.refresh(fetch, key)
        }
    }

    #[must_use]
    pub fn table(&self) -> Option<Rc<Table>> {
        self.built
            .get_or_init(|| self.build_table().map(Rc::new))
            .clone()
    }

    fn build_table(&self) -> Option<Table> {
        if self.view == PerfView::Procs {
            return Some(self.procs.table());
        }
        if self.view == PerfView::Checks {
            return self.checks.table();
        }
        let Sheet { columns, rows } = self.sheet()?;
        let unsorted = TableState::default();
        let state = self.tables.get(&self.slot()).unwrap_or(&unsorted);

        let rows = self.narrow.apply(rows, has_problems(self.view, self.by));

        Some(state.table(&self.with_problem(columns), rows))
    }

    #[must_use]
    pub fn notes(&self) -> Vec<ViewLine> {
        if self.view == PerfView::Procs {
            let mut out = self.procs.notes();
            let (_, shown, held) = self.procs.counts();
            out.extend(
                (shown == 0 && held > 0).then(|| ViewLine::plain(NO_MATCH, Token::InkMuted)),
            );
            return out;
        }
        if self.view == PerfView::Checks {
            return self.checks.notes();
        }
        if self.view == PerfView::CheckRuns {
            return self.run_notes();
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
        let empty = self.empty_note(waiting, &out);
        out.extend(empty.map(|text| ViewLine::plain(text, Token::InkMuted)));
        let history_start = self
            .perf
            .model()
            .filter(|_| self.view == PerfView::Trends)
            .and_then(|perf| perf.trends.as_ref()?.history_start.as_deref());
        out.extend(history_start.map(|start| {
            ViewLine::plain(format!("Retained history starts {start}"), Token::InkMuted)
        }));
        let spawns = self
            .perf
            .model()
            .filter(|_| self.view == PerfView::Spawns)
            .and_then(|perf| perf.spawns.as_ref());
        if let Some(found) = spawns {
            let lost = (found.lost > 0).then(|| format!("events lost {} times", found.lost));
            out.extend(
                found
                    .sites_only
                    .then(|| "only some of overbridge's own spawns".to_owned())
                    .into_iter()
                    .chain(lost)
                    .map(|note| ViewLine::plain(note, Token::InkMuted)),
            );
        }
        out.extend(self.cut().then(|| {
            ViewLine::plain(
                format!("First {MAX_ROWS} rows by default order; sorting stays within them"),
                Token::InkMuted,
            )
        }));

        out
    }

    fn run_notes(&self) -> Vec<ViewLine> {
        let mut out: Vec<ViewLine> = self.runs.error().into_iter().map(error_line).collect();
        let Some(model) = self.runs.model() else {
            return out;
        };
        let note = |text: String| ViewLine::plain(text, Token::InkMuted);
        out.push(note(self.slow.note(model.rows.len())));
        if model.rows.is_empty() {
            out.push(note("No checks finished in this window".to_owned()));
        } else if self.table().is_some_and(|table| table.rows.is_empty()) {
            out.push(note(NO_MATCH.to_owned()));
        }

        out
    }

    fn cut(&self) -> bool {
        let Some(perf) = self.perf.model() else {
            return false;
        };
        let held = match self.view {
            PerfView::Commands => perf.commands.len(),
            PerfView::Denials => perf.denials.len(),
            PerfView::Errors => perf.errors.len(),
            PerfView::Routes => perf_overbridge::routes(perf).len(),
            PerfView::CliCommands => perf_overbridge::commands(perf).len(),
            PerfView::Usage => perf.usage.len(),
            PerfView::Sessions if self.by == SessionsBy::Repo => perf.repos.len(),
            PerfView::Sessions | PerfView::Tokens => perf.workspaces.len(),
            PerfView::Prs => perf.dashboard.prs.len(),
            PerfView::Cycles => perf.dashboard.cycles.len(),
            PerfView::Reclaimed => perf.dashboard.reclaims.len(),
            PerfView::Idle => perf.dashboard.idle.len(),
            PerfView::Picks => perf.picks.as_ref().map_or(0, |found| found.skills.len()),
            PerfView::CostTotals => perf
                .cost_totals
                .as_ref()
                .map_or(0, |found| found.rows.len()),
            PerfView::Dashboard
            | PerfView::Machine
            | PerfView::Spawns
            | PerfView::Obd
            | PerfView::Trends
            | PerfView::Procs
            | PerfView::Controls
            | PerfView::Checks
            | PerfView::CheckRuns
            | PerfView::Calls
            | PerfView::Stages
            | PerfView::Skills
            | PerfView::QueueHours
            | PerfView::Findings => 0,
        };

        held >= MAX_ROWS
    }

    fn empty_note(&self, waiting: bool, errors: &[ViewLine]) -> Option<&'static str> {
        if self.narrow.is_on() && self.sheet().is_some_and(|sheet| !sheet.rows.is_empty()) {
            return self.table()?.rows.is_empty().then_some(NO_MATCH);
        }
        let listed = History::of(self.view)
            .map(|list| list.empty_in(self.perf.model()))
            .or_else(|| Cards::of(self.view).map(Cards::empty));
        if let Some(empty) = listed {
            return self.table()?.rows.is_empty().then_some(empty);
        }
        if self.view == PerfView::Usage {
            let none = self.perf.model()?.usage.is_empty() && errors.is_empty();
            return none
                .then_some("No samples yet. The server records every perf.usage-interval-seconds");
        }
        if matches!(
            self.view,
            PerfView::Machine | PerfView::Obd | PerfView::Trends
        ) {
            return self.graph_empty_note(errors);
        }
        if self.view == PerfView::Dashboard {
            if waiting {
                return errors.is_empty().then_some("Reading history\u{2026}");
            }
            return self
                .dashboard()?
                .tiles
                .is_empty()
                .then_some("No history yet. It fills as Claude and checks run");
        }
        if !matches!(self.view, PerfView::Findings | PerfView::Sessions) {
            return Some("Not in this window yet: run `overbridge perf`");
        }
        if waiting {
            return errors.is_empty().then_some("No stats yet");
        }
        if self.view != PerfView::Sessions {
            return None;
        }
        self.table()?.rows.is_empty().then(|| self.by.empty())
    }

    fn graph_empty_note(&self, errors: &[ViewLine]) -> Option<&'static str> {
        let perf = self.perf.model()?;
        let (empty, note) = if self.view == PerfView::Trends {
            (
                self.trends().is_none() && self.reach().is_none(),
                "Nothing to graph in this window",
            )
        } else if self.view == PerfView::Obd {
            (
                self.machine().is_none(),
                "No obd samples in this window. obd samples itself every 10 s",
            )
        } else {
            (
                perf.machine.is_none(),
                "No machine samples in this window. The server records every perf.usage-interval-seconds",
            )
        };

        (empty && errors.is_empty()).then_some(note)
    }

    #[must_use]
    pub fn limits(&self) -> Vec<LimitRow> {
        self.perf
            .model()
            .filter(|_| self.view == PerfView::Usage)
            .map_or_else(Vec::new, perf_usage::limits)
    }

    #[must_use]
    pub fn machine(&self) -> Option<MachinePanel> {
        let perf = self.perf.model()?;

        match self.view {
            PerfView::Machine => perf_machine::panel(perf),
            PerfView::Obd => perf_overbridge::daemon(perf),
            PerfView::Dashboard
            | PerfView::Sessions
            | PerfView::Stages
            | PerfView::Cycles
            | PerfView::Prs
            | PerfView::Usage
            | PerfView::Tokens
            | PerfView::Skills
            | PerfView::Reclaimed
            | PerfView::Idle
            | PerfView::Spawns
            | PerfView::Routes
            | PerfView::CliCommands
            | PerfView::Trends
            | PerfView::Procs
            | PerfView::Controls
            | PerfView::Picks
            | PerfView::CostTotals
            | PerfView::Checks
            | PerfView::QueueHours
            | PerfView::CheckRuns
            | PerfView::Commands
            | PerfView::Calls
            | PerfView::Denials
            | PerfView::Errors
            | PerfView::Findings => None,
        }
    }

    #[must_use]
    pub fn footer(&self) -> Vec<ViewLine> {
        if self.view == PerfView::Procs {
            return self.procs.footer();
        }
        if let Some(list) = History::of(self.view) {
            let table = self.table();
            let picked = table
                .as_deref()
                .and_then(|table| table.rows.get(table.selected?));

            return picked
                .zip(self.perf.model())
                .map_or_else(Vec::new, |(row, perf)| {
                    list.detail(perf, &row.id, &self.labels)
                });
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
            out.push(ViewLine::plain("Reasons not actioned", Token::InkMuted));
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
                    format!(
                        "{:>6}d  {}",
                        row.idle_days,
                        named(&self.labels, &clean(&row.ws))
                    ),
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
        hover: None,
    }
}

fn share(pct: Option<u8>, text: String, token: Token) -> Cell {
    Cell {
        value: pct.map(|pct| Value::Number(pct.into())),
        text,
        token,
        hover: None,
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
                hover: None,
            },
            count(row.findings, Token::InkMuted),
            count(row.actioned, Token::InkMuted),
            count(row.not_actioned, Token::InkMuted),
            count(row.left, Token::InkMuted),
            count(row.duplicates, Token::InkMuted),
            count(row.pending, Token::InkMuted),
            share(line.noise_pct, pct(line.noise_pct), Token::StatusAttention),
            share(line.actioned_pct, bar, Token::StatusDone),
        ],
    }
}

impl Pane<Vec<ViewLine>> for PerfPane {
    fn title(&self) -> String {
        "Perf".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        let name = key_name(key);
        if name == "/" && has_text_filter(self.view) {
            self.focus_filter = true;
            return KeyOutcome::Consumed;
        }
        if name == "x" && has_problems(self.view, self.by) {
            self.toggle_problems();
            return KeyOutcome::Consumed;
        }
        if self.view == PerfView::Procs {
            self.stale();
            if self.procs.key(key) == KeyOutcome::Consumed {
                return KeyOutcome::Consumed;
            }
        }
        if self.view == PerfView::Checks && !matches!(name.as_str(), "v" | "r" | "w") {
            return self.checks_mut().key(key);
        }
        if self.view == PerfView::Dashboard && self.dashboard_key(&name) {
            return KeyOutcome::Consumed;
        }

        match name.as_str() {
            " " => {}
            "t" => self.step_slow(),
            "v" => self.show(self.view.next()),
            "w" => {
                if self.view.windowed() {
                    self.set_window(self.window.next());
                }
            }
            "r" => self.reload(),
            "b" => self.regroup(),
            "p" if self.view == PerfView::Trends => {
                self.pick_turns_per(!self.turns_per_workspace());
            }
            "tab" if self.view == PerfView::Calls => {
                self.narrow.cycle(chips_of(self.view, self.by));
                self.narrowed();
            }
            "tab" => {
                self.findings = self
                    .findings
                    .saturating_add(1)
                    .checked_rem(FINDINGS.len())
                    .unwrap_or_default();
            }
            _ if self.view == PerfView::Procs => return KeyOutcome::Ignored,
            _ => {
                let shown = self.table().unwrap_or_else(|| {
                    Rc::new(TableState::default().table(&self.columns(), Vec::new()))
                });
                return self.state().key(key, &shown);
            }
        }
        self.stale();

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
        if let Some(found) = self.dashboard() {
            let at = self.section();
            out.extend(found.sections.iter().enumerate().map(|(index, section)| {
                let mut line = ViewLine::plain(section.title.clone(), Token::Ink);
                line.selected = index == at;
                line
            }));
        }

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

    const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");

    struct Canned(String);

    impl Fetch for Canned {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.clone())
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
    fn the_overbridge_views_show_obds_process_its_routes_and_the_commands() {
        let mut pane = PerfPane::default();
        pane.refresh(&Canned(PERF.to_owned()), &ViewKey::Perf(pane.window()));
        let mut ids = |view| {
            pane.show(view);
            pane.table().map_or_else(Vec::new, |table| {
                let mut ids: Vec<String> = table.rows.iter().map(|row| row.id.clone()).collect();
                ids.sort();
                ids
            })
        };

        assert_eq!(ids(PerfView::Routes), ["GET /status", "GET /view/perf/24h"]);
        assert_eq!(ids(PerfView::CliCommands), ["gh pr-state", "status"]);
        pane.show(PerfView::Obd);
        let graphs: Vec<String> = pane.machine().map_or_else(Vec::new, |panel| {
            panel
                .graphs
                .iter()
                .map(|graph| format!("{} {}", graph.name, graph.latest))
                .collect()
        });
        assert_eq!(graphs, ["obd CPU 4.0%", "obd memory 71 MB"]);
    }

    #[test]
    fn an_unread_call_store_is_not_told_as_no_commands() {
        let mut perf: serde_json::Value = serde_json::from_str(PERF).expect("fixture");
        perf["overbridge"]["commands"] = serde_json::Value::Null;
        let mut pane = PerfPane::default();
        pane.refresh(
            &Canned(perf.to_string()),
            &ViewKey::Perf(PerfWindow::default()),
        );
        pane.show(PerfView::CliCommands);

        let notes: Vec<String> = pane.notes().iter().map(ViewLine::text).collect();

        assert_eq!(notes, ["The call store is not ready or could not be read"]);
    }

    #[test]
    fn the_next_view_key_walks_the_list_and_wraps() {
        let mut pane = PerfPane::default();
        let mut seen = Vec::new();

        for _ in 0..29 {
            seen.push(pane.view_shown().label());
            press(&mut pane, "v");
        }

        assert_eq!(
            seen,
            [
                "Dashboard",
                "Sessions",
                "Lifecycle stages",
                "Cycle time",
                "Trends",
                "PRs",
                "Usage",
                "Tokens",
                "Cost totals",
                "Skills",
                "Reclaimed",
                "Idle claims",
                "Machine",
                "Spawns",
                "Procs",
                "Button use",
                "Recommended picks",
                "Checks",
                "Queue by hour",
                "Check runs",
                "Commands",
                "Bash, REPL and tool calls",
                "Tool denials",
                "Errors",
                "Review findings",
                "obd process",
                "obd requests",
                "CLI commands",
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
        pane.show(PerfView::Procs);
        press(&mut pane, "w");

        assert_eq!(
            (first.as_str(), next.as_str(), path(&pane).as_str()),
            ("/view/perf/24h", "/view/perf/7d", "/view/perf/7d")
        );
    }

    #[test]
    fn the_machine_view_draws_the_picked_window_and_says_when_it_has_no_samples() {
        let mut pane = PerfPane::default();
        pane.show(PerfView::Machine);
        press(&mut pane, "w");
        let key = ViewKey::Perf(PerfWindow::Week);

        pane.refresh(&Canned(PERF.to_owned()), &key);
        let drawn = pane.machine().map(|panel| panel.graphs.len());
        let mut bare: Perf = serde_json::from_str(PERF).unwrap();
        bare.machine = None;
        pane.refresh(&Canned(serde_json::to_string(&bare).unwrap()), &key);
        let notes: Vec<String> = pane
            .notes()
            .iter()
            .map(|line| line.spans.iter().map(|span| span.text.as_str()).collect())
            .collect();

        assert_eq!((drawn, pane.machine()), (Some(4), None));
        assert!(
            notes
                .last()
                .is_some_and(|note| note.starts_with("No machine samples in this window"))
        );
    }

    #[test]
    fn the_spawns_view_graphs_the_rate_lists_the_breakdown_and_words_its_limits() {
        let mut perf: Perf = serde_json::from_str(PERF).unwrap();
        perf.spawns = serde_json::from_value(serde_json::json!({
            "from": 0, "to": 3_600_000, "perMin": [null, 12.5], "now": 12.5, "avg": 8, "peak": 20,
            "sitesOnly": true, "lost": 3,
            "rows": [
                {"program": "git", "word": "status", "caller": "obd", "bucket": "overbridge", "perMin": 6.5},
                {"program": "rg", "caller": "agent", "bucket": "agent", "perMin": 1.5},
            ],
        }))
        .unwrap();
        let mut pane = PerfPane::default();
        pane.show(PerfView::Spawns);
        let key = ViewKey::Perf(pane.window());
        let notes =
            |pane: &PerfPane| -> Vec<String> { pane.notes().iter().map(ViewLine::text).collect() };

        pane.refresh(&Canned(serde_json::to_string(&perf).unwrap()), &key);
        let summary = pane.flow().map(|panel| panel.graph.summary);
        let shown: Vec<String> = pane.view().iter().map(ViewLine::text).collect();
        perf.spawns = None;
        pane.refresh(&Canned(serde_json::to_string(&perf).unwrap()), &key);

        assert_eq!(
            summary.as_deref(),
            Some("now 12 \u{b7} avg 8 \u{b7} peak 20")
        );
        assert_eq!(
            shown,
            [
                "only some of overbridge's own spawns",
                "events lost 3 times",
                "git  status  obd  overbridge  6.5",
                "rg    agent  agent  1.5",
            ]
        );
        assert_eq!(
            (pane.flow(), notes(&pane)),
            (None, vec!["No spawns recorded yet.".to_owned()])
        );
    }

    #[test]
    fn the_trends_view_says_where_history_starts_and_when_nothing_ended() {
        let mut pane = PerfPane::default();
        pane.show(PerfView::Trends);
        let key = ViewKey::Perf(pane.window());
        let notes =
            |pane: &PerfPane| -> Vec<String> { pane.notes().iter().map(ViewLine::text).collect() };

        pane.refresh(&Canned(PERF.to_owned()), &key);
        let drawn = (notes(&pane), pane.trends().map(|rows| rows.len()));
        press(&mut pane, "b");
        let split = pane.trends().and_then(|rows| rows[0].repo.clone());
        let mut filtered: Perf = serde_json::from_str(PERF).unwrap();
        if let Some(trends) = filtered.trends.as_mut() {
            trends.series.clear();
            trends.loops.clear();
            trends.prs.clear();
            trends
                .turns
                .retain(|series| series.per == ob_proto::gui::perf::PerfTurnsPer::Pr);
        }
        pane.refresh(&Canned(serde_json::to_string(&filtered).unwrap()), &key);
        press(&mut pane, "p");
        assert!(notes(&pane).contains(&"Nothing to graph in this window".to_owned()));
        let mut bare: Perf = serde_json::from_str(PERF).unwrap();
        bare.trends = None;
        pane.refresh(&Canned(serde_json::to_string(&bare).unwrap()), &key);

        assert_eq!(
            (drawn, split.as_deref(), notes(&pane)),
            (
                (
                    vec!["Retained history starts 2026-12-20".to_owned()],
                    Some(1)
                ),
                Some("alpha"),
                vec!["Nothing to graph in this window".to_owned()]
            )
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
    fn enter_opens_the_full_view_of_the_picked_section() {
        const PERF: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");
        let mut pane = PerfPane::default();
        let fetch = Canned(PERF.to_owned());
        pane.refresh(&fetch, &ViewKey::Perf(pane.window()));

        press(&mut pane, "enter");
        let first = pane.view_shown();
        pane.show(PerfView::Dashboard);
        press(&mut pane, "j");
        press(&mut pane, "enter");

        assert_eq!(
            (first, pane.view_shown(), pane.section()),
            (PerfView::Sessions, PerfView::Tokens, 0)
        );
    }

    #[test]
    fn the_reload_key_asks_once() {
        let mut pane = PerfPane::default();

        press(&mut pane, "r");

        assert_eq!((pane.take_reload(), pane.take_reload()), (true, false));
    }

    fn sessions() -> PerfPane {
        let mut pane = PerfPane::default();
        pane.show(PerfView::Sessions);
        pane.refresh(&Canned(PERF.to_owned()), &ViewKey::Perf(pane.window()));
        pane
    }

    fn column(table: &Table, title: &str) -> Vec<String> {
        let at = table
            .columns
            .iter()
            .position(|column| column.title == title)
            .expect(title);
        table
            .rows
            .iter()
            .map(|row| row.cells[at].text.clone())
            .collect()
    }

    #[rstest::rstest]
    #[case::denials("/denials", PerfView::Denials)]
    #[case::workspaces("/workspaces", PerfView::Sessions)]
    #[case::prs("/dashboard/prs", PerfView::Prs)]
    #[case::cycles("/dashboard/cycles", PerfView::Cycles)]
    #[case::reclaims("/dashboard/reclaims", PerfView::Reclaimed)]
    #[case::idle("/dashboard/idle", PerfView::Idle)]
    fn a_list_the_server_cut_says_so(#[case] list: &str, #[case] view: PerfView) {
        let mut perf: serde_json::Value = serde_json::from_str(PERF).expect("json");
        let held = perf.pointer_mut(list).expect(list);
        *held = vec![held[0].clone(); 500].into();
        let mut pane = PerfPane::default();
        pane.show(view);
        pane.refresh(&Canned(perf.to_string()), &ViewKey::Perf(pane.window()));

        let notes: Vec<String> = pane.notes().into_iter().map(|line| line.text()).collect();

        assert_eq!(
            notes,
            ["First 500 rows by default order; sorting stays within them"]
        );
    }

    #[test]
    fn a_table_is_built_once_until_something_changes_it() {
        let mut pane = sessions();
        let built = pane.table().expect("a table");
        std::hint::black_box((pane.notes(), pane.footer()));
        let kept = Rc::ptr_eq(&built, &pane.table().expect("a table"));

        pane.sort_by(1);
        let sorted = pane.table().expect("a table");

        assert_eq!(
            (
                kept,
                Rc::ptr_eq(&built, &sorted),
                sorted.sort.map(|sort| sort.column)
            ),
            (true, false, Some(1))
        );
    }

    #[test]
    fn sessions_list_each_workspace_with_the_tui_columns() {
        let table = sessions().table().expect("a table");

        let titles: Vec<&str> = table.columns.iter().map(|column| column.title).collect();

        assert_eq!(
            titles,
            [
                "Workspace",
                "Sessions",
                "Model",
                "Tools",
                "Blocked on you",
                "Idle",
                "Real tokens",
                "Cache tokens",
                "Cache hits",
                "Context",
                "Turns",
                "In turns",
                "Checks",
                "Check time",
                "Peak context",
                "Problem",
            ]
        );
    }

    #[test]
    fn the_group_key_switches_to_repos_and_back() {
        let mut pane = sessions();
        let first = |pane: &PerfPane| pane.table().expect("a table").columns[0].title;

        press(&mut pane, "b");
        let grouped = first(&pane);
        press(&mut pane, "b");

        assert_eq!((grouped, first(&pane)), ("Repo", "Workspace"));
    }

    #[test]
    fn each_grouping_keeps_its_own_sort() {
        let mut pane = sessions();
        pane.sort_by(1);

        press(&mut pane, "b");
        let repos = pane.table().expect("a table").sort;
        press(&mut pane, "b");
        let workspaces = pane.table().expect("a table").sort.map(|sort| sort.column);

        assert_eq!((repos, workspaces), (None, Some(1)));
    }

    #[test]
    fn a_workspace_row_reads_its_figures() {
        let mut perf: serde_json::Value = serde_json::from_str(PERF).expect("json");
        let summary = &mut perf["workspaces"][0]["summary"];
        summary["modelMs"] = 125_000.into();
        for (field, value) in [
            ("calls", 3),
            ("input", 100),
            ("output", 900),
            ("cacheCreate", 1000),
            ("cacheRead", 36_450),
            ("meanContext", 12_000),
            ("hitPct", 90),
        ] {
            summary["tokens"][field] = value.into();
        }
        let mut pane = PerfPane::default();
        pane.show(PerfView::Sessions);
        pane.refresh(&Canned(perf.to_string()), &ViewKey::Perf(pane.window()));
        let table = pane.table().expect("a table");

        let shown: Vec<String> = [
            "Model",
            "Real tokens",
            "Cache tokens",
            "Cache hits",
            "Context",
        ]
        .iter()
        .map(|title| column(&table, title)[0].clone())
        .collect();

        assert_eq!(shown, ["2m05s", "1000", "37.5k", "90.0%", "12.0k"]);
    }

    #[test]
    fn a_workspace_with_no_model_calls_shows_no_token_figures() {
        let table = sessions().table().expect("a table");

        let shown: Vec<String> = [
            "Real tokens",
            "Cache tokens",
            "Cache hits",
            "Context",
            "Peak context",
        ]
        .iter()
        .map(|title| column(&table, title)[0].clone())
        .collect();

        assert_eq!(shown, ["-", "-", "-", "-", "-"]);
    }

    #[test]
    fn a_repo_row_names_its_slowest_group_and_share() {
        let mut pane = sessions();
        press(&mut pane, "b");

        let table = pane.table().expect("a table");

        assert_eq!(column(&table, "Slowest group"), ["z 55.6%", "-"]);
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
    fn a_findings_row_counts_the_left_and_dropped_apart_from_pending() {
        let mut stats: serde_json::Value = serde_json::from_str(STATS).expect("json");
        let row = &mut stats["findings"]["sources"][0];
        for (field, value) in [("left", 7), ("duplicates", 5), ("pending", 3)] {
            row[field] = value.into();
        }
        let mut pane = PerfPane::default();
        pane.show(PerfView::Findings);
        pane.refresh(&Canned(stats.to_string()), &ViewKey::Stats);
        let table = pane.table().expect("a table");

        let shown = ["Left for you", "Overlap drops", "Pending"]
            .map(|title| column(&table, title)[0].clone());

        assert_eq!(shown, ["7", "5", "3"]);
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

    fn marked_commands() -> PerfPane {
        let mut perf: serde_json::Value = serde_json::from_str(PERF).expect("fixture");
        let row = perf["commands"][0].clone();
        perf["commands"] = [
            ("cargo test", Some("Fails 1 in 3"), "failing"),
            ("cargo clippy", None, "lint"),
        ]
        .into_iter()
        .map(|(label, problem, chip)| {
            let mut row = row.clone();
            row["label"] = label.into();
            row["marks"] = serde_json::json!({"problem": problem, "chips": [chip]});
            row
        })
        .collect();
        let mut pane = PerfPane::default();
        pane.refresh(
            &Canned(perf.to_string()),
            &ViewKey::Perf(PerfWindow::default()),
        );
        pane.show(PerfView::Commands);

        pane
    }

    fn labels(pane: &PerfPane) -> Vec<String> {
        pane.table()
            .expect("table")
            .rows
            .iter()
            .map(|row| row.cells[0].text.clone())
            .collect()
    }

    #[rstest::rstest]
    #[case::problems_only(|pane: &mut PerfPane| pane.toggle_problems(), &["cargo test"])]
    #[case::a_chip(|pane: &mut PerfPane| pane.toggle_chip(PerfChip::Lint), &["cargo clippy"])]
    #[case::typed_text(|pane: &mut PerfPane| pane.set_filter("CLIP"), &["cargo clippy"])]
    #[case::the_problem_itself(|pane: &mut PerfPane| pane.set_filter("fails"), &["cargo test"])]
    #[case::both_chips(
        |pane: &mut PerfPane| {
            pane.toggle_chip(PerfChip::Lint);
            pane.toggle_chip(PerfChip::Failing);
        },
        &["cargo test", "cargo clippy"],
    )]
    fn a_filter_narrows_the_table(#[case] narrow: fn(&mut PerfPane), #[case] shown: &[&str]) {
        let mut pane = marked_commands();

        narrow(&mut pane);

        assert_eq!(labels(&pane), shown);
    }

    #[test]
    fn a_problem_is_named_in_its_column_and_counted_beside_its_view() {
        let pane = marked_commands();
        let table = pane.table().expect("table");

        assert_eq!(
            table.columns.last().map(|column| column.title),
            Some("Problem")
        );
        assert_eq!(
            table.rows[0].cells.last().map(|cell| cell.text.as_str()),
            Some("Fails 1 in 3")
        );
        assert_eq!(pane.problem_count(PerfView::Commands), 1);
    }

    #[test]
    fn another_view_starts_unfiltered() {
        let mut pane = marked_commands();
        press(&mut pane, "x");

        pane.show(PerfView::Errors);
        pane.show(PerfView::Commands);

        assert_eq!(labels(&pane), ["cargo test", "cargo clippy"]);
    }

    #[test]
    fn a_filter_that_matches_nothing_says_so() {
        let mut pane = marked_commands();

        pane.set_filter("nothing like it");

        let notes: Vec<String> = pane.notes().iter().map(ViewLine::text).collect();
        assert_eq!(notes, ["No rows match these filters"]);
    }

    fn queued(running: bool, elapsed: u64) -> PerfPane {
        let queue = serde_json::json!({"checks": [{
            "id": "a", "running": running, "check": "just test", "repo": "r",
            "ws": "w", "elapsedMs": elapsed, "estimateMs": 60,
        }]});
        let mut pane = PerfPane::default();
        pane.refresh(&Canned(queue.to_string()), &ViewKey::Checks);
        pane.show(PerfView::Checks);

        pane
    }

    #[rstest::rstest]
    #[case::running_past_it(true, 90, 1)]
    #[case::running_within_it(true, 30, 0)]
    #[case::still_waiting(false, 90, 0)]
    fn a_check_past_its_estimate_is_a_problem(
        #[case] running: bool,
        #[case] elapsed: u64,
        #[case] problems: usize,
    ) {
        let pane = queued(running, elapsed);

        assert_eq!(pane.problem_count(PerfView::Checks), problems);
    }

    #[test]
    fn no_key_acts_on_a_check_the_filter_hides() {
        let mut pane = queued(false, 10);
        pane.select("a");

        pane.toggle_chip(PerfChip::Running);
        press(&mut pane, "d");

        assert_eq!((pane.checks().picked(), pane.notes().len()), (None, 2));
    }

    fn runs(keys: &[&str]) -> PerfPane {
        const RUNS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.runs.json");
        let mut pane = PerfPane::default();
        pane.show(PerfView::CheckRuns);
        let key = pane.runs_key();
        pane.refresh(&Canned(RUNS.to_owned()), &key);
        for name in keys {
            press(&mut pane, name);
        }

        pane
    }

    #[test]
    fn check_runs_list_newest_first_with_their_times_and_context() {
        let table = runs(&[]).table().expect("a table");

        let shown: Vec<Vec<&str>> = table
            .rows
            .iter()
            .map(|row| row.cells.iter().map(|cell| cell.text.as_str()).collect())
            .collect();

        assert_eq!(
            shown,
            [
                [
                    "5m00s ago",
                    "nx test web",
                    "fix-login",
                    "✓ ok",
                    "12s",
                    "0s",
                    "+300",
                    ""
                ],
                [
                    "9m00s ago",
                    "cargo test -p api",
                    "dark-mode",
                    "✗ exit 1",
                    "1m35s",
                    "4s",
                    "-",
                    "Failed",
                ],
            ]
        );
    }

    #[test]
    fn the_slow_key_steps_the_threshold_a_run_is_marked_by() {
        let slow = |keys: &[&str]| {
            let mut pane = runs(keys);
            pane.toggle_chip(PerfChip::Slow);
            pane.table().map_or(0, |table| table.rows.len())
        };

        // 1m, then 5m, then 10s; the runs took 12s and 1m35s.
        assert_eq!([slow(&[]), slow(&["t"]), slow(&["t", "t"])], [1, 0, 2]);
    }

    #[test]
    fn the_text_filter_narrows_check_runs_by_any_cell() {
        let mut pane = runs(&[]);

        pane.set_filter("DARK");
        let shown: Vec<String> = pane
            .table()
            .expect("a table")
            .rows
            .iter()
            .map(|row| row.cells[2].text.clone())
            .collect();

        assert_eq!(shown, ["dark-mode"]);
    }

    #[test]
    fn check_runs_are_read_for_the_picked_window_before_their_view_is_opened() {
        let mut pane = PerfPane::default();

        press(&mut pane, "w");
        let paths: Vec<String> = pane
            .view_keys()
            .iter()
            .map(ViewKey::path)
            .filter(|path| path.contains("runs"))
            .collect();

        assert_eq!(paths, ["/view/checks/runs/7d"]);
    }

    #[test]
    fn every_card_opens_its_table_sorted_by_its_measure_largest_first() {
        const FULL: &str = include_str!("../../../proto/fixtures/gui/gui-perf.full.json");
        let perf = serde_json::from_str(FULL).expect("json");

        for section in dashboard(&perf, &Labels::default()).sections {
            let opens = section.opens.expect("every card has a table");
            let mut pane = PerfPane::default();

            pane.open(opens);

            let columns = pane.columns();
            let sorted = pane
                .tables
                .get(&pane.slot())
                .and_then(TableState::sort)
                .map(|sort| (columns[sort.column].title, sort.descending));
            assert_eq!(pane.view_shown(), opens.view, "{}", section.title);
            assert_eq!(sorted, Some((opens.column, true)), "{}", section.title);
        }
    }
}
