use std::collections::BTreeMap;

use ob_proto::gui::Labels;
use ob_proto::gui::checks::Trends;

use ob_gui_api::{Key, KeyOutcome, Pane, Token, key_name};
use ob_proto::gui::checks::{
    Checks, Grouping, Row as ChecksRow, SortValue as ChecksSort, Tone as ChecksTone,
    ViewName as ChecksViewName,
};
use ob_table::{
    CALL_KINDS, CHECK_KINDS, CallFilter, Cell, Column, FilterKind, Kind, Outcome, SortState,
    duration_text, flip_direction, natural_desc, pass_pct, sort_rows, step_column,
};

use crate::call::{ActionCall, check_kill_call, check_move_call};
use crate::chart::Graph;
use crate::checks_screen::{CheckAct, CheckHead, CheckLine, CheckTile, ChecksScreen, RowActs};
use crate::checks_trends::{SplitBy, graphs, legend, spread_graphs, target_graphs};
use crate::fetch::Fetch;
use crate::key::{ViewKey, plain};
use crate::labels::named;
use crate::lines::step;
use crate::slot::Slot;

const VIEWS: [(ChecksViewName, &str); 7] = [
    (ChecksViewName::Queue, "Queue"),
    (ChecksViewName::Runs, "Check runs"),
    (ChecksViewName::Targets, "Targets"),
    (ChecksViewName::Commands, "By command"),
    (ChecksViewName::Bash, "Bash calls"),
    (ChecksViewName::Repl, "REPL calls"),
    (ChecksViewName::Tools, "Tool calls"),
];
const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];
const GROUPINGS: [(Grouping, &str); 3] = [
    (Grouping::Exact, "Exact"),
    (Grouping::Close, "Close"),
    (Grouping::Target, "Target"),
];
const SPLIT_LABELS: &[&str] = &["By kind", "By workspace"];
const GROUPING_LABELS: &[&str] = &["Exact", "Close", "Target"];
const TARGET_KINDS: &[FilterKind] = &[FilterKind::All, FilterKind::Slow, FilterKind::Failed];

macro_rules! value {
    ($at:literal) => {
        (stringify!($at), |row: &ChecksRow| value_at(row, $at))
    };
}

type Value = fn(&ChecksRow) -> Option<Cell>;

const VALUES: [(&str, Value); 9] = [
    value!(0),
    value!(1),
    value!(2),
    value!(3),
    value!(4),
    value!(5),
    value!(6),
    value!(7),
    value!(8),
];

fn value_at(row: &ChecksRow, at: usize) -> Option<Cell> {
    row.sort.get(at)?.as_ref().map(|value| match value {
        ChecksSort::Number(figure) => Cell::Float(figure.get()),
        ChecksSort::Text(text) => Cell::Text(text.clone()),
    })
}

fn columns(model: &Checks) -> Vec<Column<ChecksRow>> {
    model
        .columns
        .iter()
        .zip(VALUES)
        .map(|(column, (id, value))| Column {
            id,
            label: "",
            kind: if column.numeric {
                Kind::Number
            } else {
                Kind::Text
            },
            starts_asc: column.starts_asc,
            value,
        })
        .collect()
}

const fn default_sort(view: ChecksViewName) -> Option<SortState> {
    let column = match view {
        ChecksViewName::Runs => "5",
        ChecksViewName::Targets => "2",
        ChecksViewName::Commands => "1",
        ChecksViewName::Bash | ChecksViewName::Repl => "3",
        ChecksViewName::Tools => "4",
        ChecksViewName::Queue | ChecksViewName::Unknown => return None,
    };

    Some(SortState { column, desc: true })
}

fn waited_ms(row: &ChecksRow) -> Option<f64> {
    match value_at(row, 4) {
        Some(Cell::Float(ms)) => Some(ms),
        _ => None,
    }
}

fn outcome_of(row: &ChecksRow) -> Option<Outcome> {
    let name = row.outcome?.as_str();

    Outcome::ALL
        .into_iter()
        .find(|outcome| outcome.name() == name)
}

fn kept(row: &ChecksRow, filter: CallFilter) -> bool {
    match filter.kind {
        FilterKind::All => true,
        FilterKind::Slow => row.ms.is_some_and(|ms| ms > filter.slow_ms),
        FilterKind::Failed => row.failed,
        FilterKind::Retried => row.retried,
        FilterKind::Outcome => outcome_of(row) == Some(filter.outcome),
        FilterKind::Large => row.chars.is_some_and(|chars| {
            chars.get() > f64::from(u32::try_from(filter.large_chars).unwrap_or(u32::MAX))
        }),
    }
}

#[derive(Debug)]
struct Kill {
    ticket: String,
    question: String,
}

#[derive(Debug)]
pub struct ChecksPane {
    slot: Slot<Checks>,
    view: ChecksViewName,
    window: Option<&'static str>,
    sorts: BTreeMap<&'static str, Option<SortState>>,
    filter: CallFilter,
    cursor: usize,
    selected: Option<String>,
    confirm: Option<Kill>,
    message: String,
    done: String,
    call: Option<ActionCall>,
    read: bool,
    split: SplitBy,
    /// Which of the grouping choices the commands view lists.
    grouping: usize,
    labels: Labels,
}

impl Default for ChecksPane {
    fn default() -> Self {
        Self {
            slot: Slot::default(),
            view: ChecksViewName::Queue,
            window: None,
            sorts: BTreeMap::new(),
            filter: CallFilter::default(),
            cursor: 0,
            selected: None,
            confirm: None,
            message: String::new(),
            done: String::new(),
            call: None,
            read: false,
            split: SplitBy::default(),
            grouping: 0,
            labels: Labels::default(),
        }
    }
}

impl ChecksPane {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn view_key(&self) -> ViewKey {
        let name = self.view.as_str();

        ViewKey::CheckViews(
            self.window
                .map_or_else(|| name.to_owned(), |window| format!("{name}/{window}")),
        )
    }

    #[must_use]
    pub const fn shows_queue(&self) -> bool {
        matches!(self.view, ChecksViewName::Queue)
    }

    pub fn refresh(&mut self, fetch: &dyn Fetch) -> bool {
        let key = self.view_key();
        let changed = self.slot.refresh(fetch, &key);

        if changed {
            self.follow();
        }

        changed
    }

    pub const fn take_call(&mut self) -> Option<ActionCall> {
        self.call.take()
    }

    pub const fn take_read(&mut self) -> bool {
        std::mem::replace(&mut self.read, false)
    }

    pub fn posted(&mut self, result: Result<(), String>) {
        let done = std::mem::take(&mut self.done);

        self.message = match result {
            Ok(()) => done,
            Err(why) => plain(&why),
        };
        self.read = true;
    }

    fn sort(&self) -> Option<SortState> {
        self.sorts
            .get(self.view.as_str())
            .copied()
            .unwrap_or_else(|| default_sort(self.view))
    }

    fn rows(&self) -> Vec<ChecksRow> {
        let Some(model) = self.slot.model() else {
            return Vec::new();
        };
        let grouping = GROUPINGS.get(self.grouping).map(|(by, _)| *by);

        let at = workspace_column(model);
        let named: Vec<ChecksRow> = model
            .rows
            .iter()
            .map(|row| titled_row(row.clone(), at, &self.labels))
            .collect();

        sort_rows(&named, &columns(model), self.sort())
            .into_iter()
            .filter(|row| row.group.is_none() || row.group == grouping)
            .filter(|row| kept(row, self.filter))
            .collect()
    }

    fn follow(&mut self) {
        let rows = self.rows();

        if let Some(at) = self
            .selected
            .as_ref()
            .and_then(|key| rows.iter().position(|row| &row.key == key))
        {
            self.cursor = at;
        }
        self.settle(&rows);
    }

    fn settle(&mut self, rows: &[ChecksRow]) {
        self.cursor = self.cursor.min(rows.len().saturating_sub(1));
        self.selected = rows.get(self.cursor).map(|row| row.key.clone());
    }

    fn top(&mut self) {
        self.cursor = 0;
        let rows = self.rows();
        self.settle(&rows);
    }

    fn reset(&mut self) {
        self.slot = Slot::default();
        self.cursor = 0;
        self.selected = None;
        self.read = true;
    }

    fn next_view(&mut self) {
        let at = self.tab().saturating_add(1);

        self.show(if at < VIEWS.len() { at } else { 0 });
    }

    fn tab(&self) -> usize {
        VIEWS
            .iter()
            .position(|(view, _)| *view == self.view)
            .unwrap_or_default()
    }

    fn show(&mut self, tab: usize) {
        if let Some((view, _)) = VIEWS.get(tab) {
            self.view = *view;
        }
        self.filter.kind = FilterKind::All;
        self.reset();
    }

    fn next_window(&mut self) {
        let at = WINDOWS
            .iter()
            .position(|window| *window == self.window_shown())
            .map_or(0, |at| at.saturating_add(1));

        self.window = WINDOWS.get(at).or_else(|| WINDOWS.first()).copied();
        self.reset();
    }

    fn window_shown(&self) -> &'static str {
        self.window.unwrap_or(match self.view {
            ChecksViewName::Queue | ChecksViewName::Runs => "24h",
            ChecksViewName::Targets | ChecksViewName::Commands => "7d",
            ChecksViewName::Bash
            | ChecksViewName::Repl
            | ChecksViewName::Tools
            | ChecksViewName::Unknown => "1h",
        })
    }

    const fn kinds(&self) -> &'static [FilterKind] {
        match self.view {
            ChecksViewName::Queue => &[],
            ChecksViewName::Runs => CHECK_KINDS,
            ChecksViewName::Targets | ChecksViewName::Commands => TARGET_KINDS,
            ChecksViewName::Bash
            | ChecksViewName::Repl
            | ChecksViewName::Tools
            | ChecksViewName::Unknown => CALL_KINDS,
        }
    }

    fn filter_key(&mut self, key: &str) {
        if key == "/" {
            self.filter = self.filter.next_kind(self.kinds());
        } else if let Some(next) = self.filter.next_threshold() {
            self.filter = next;
        } else {
            "t sets the threshold of the slow, large and outcome filters"
                .clone_into(&mut self.message);
        }
        self.top();
    }

    fn resort(&mut self, key: &str) {
        let Some(model) = self.slot.model() else {
            return;
        };
        let columns = columns(model);
        let next = match key {
            "S" => flip_direction(self.sort(), &columns),
            ">" | "]" => step_column(self.sort(), &columns, true),
            _ => step_column(self.sort(), &columns, false),
        };

        self.sorts.insert(self.view.as_str(), next);
        self.follow();
    }

    fn move_cursor(&mut self, key: &str) {
        let rows = self.rows();

        self.cursor = match key {
            "j" | "down" => step(self.cursor, 1, rows.len()),
            "k" | "up" => step(self.cursor, -1, rows.len()),
            "g" => 0,
            _ => rows.len().saturating_sub(1),
        };
        self.settle(&rows);
    }

    fn queue_key(&mut self, key: &str) -> bool {
        let way = match key {
            "d" => None,
            "K" => Some("up"),
            "J" => Some("down"),
            "T" => Some("top"),
            "B" => Some("bottom"),
            _ => return false,
        };
        let Some(row) = self.rows().get(self.cursor).cloned() else {
            return true;
        };

        match way {
            None => {
                let question = format!("Kill {}?", self.described(&row));

                self.message.clone_from(&question);
                self.confirm = Some(Kill {
                    ticket: row.key,
                    question,
                });
            }
            Some(_) if row.running => {
                "A running check has already started; only waiting checks move"
                    .clone_into(&mut self.message);
            }
            Some(_) if !self.in_queue_order() => {
                "Sort by # (queue order) to move checks".clone_into(&mut self.message);
            }
            Some(way) => {
                self.call = Some(check_move_call(&row.key, way));
            }
        }

        true
    }

    fn note_kill(&mut self, ticket: &str) {
        if let Some(row) = self.rows().iter().find(|row| row.key == ticket) {
            self.done = format!("Killed {}", self.described(row));
        }
    }

    /// The check as a line with no hover says it, its workspace's name beside the title.
    fn described(&self, row: &ChecksRow) -> String {
        let name = self.slot.model().and_then(|model| {
            let at = workspace_column(model)?;

            model
                .rows
                .iter()
                .find(|raw| raw.key == row.key)?
                .cells
                .get(at)
        });
        let cell = |at: usize| row.cells.get(at).map_or("", String::as_str);
        let ws = name.map_or_else(|| cell(1).to_owned(), |name| named(&self.labels, name));

        plain(&format!("{ws}/{}: {}", cell(2), cell(6)))
    }

    fn press(&mut self, key: &str) -> bool {
        self.message.clear();

        if let Some(Kill { ticket, .. }) = self.confirm.take() {
            if key == "y" {
                self.note_kill(&ticket);
                self.call = Some(check_kill_call(&ticket));
            }

            return true;
        }
        let queue = self.shows_queue();

        match key {
            "j" | "down" | "k" | "up" | "g" | "G" => self.move_cursor(key),
            ">" | "]" | "<" | "[" | "S" => self.resort(key),
            "r" => self.read = true,
            "v" => self.next_view(),
            "w" => self.next_window(),
            "b" if self.view == ChecksViewName::Commands => {
                let next = self.grouping.saturating_add(1);
                self.group_by(next.checked_rem(GROUPINGS.len()).unwrap_or_default());
            }
            "b" => self.split = self.split.next(),
            "/" | "t" if !queue => self.filter_key(key),
            _ if queue => return self.queue_key(key),
            _ => return false,
        }

        true
    }

    fn in_queue_order(&self) -> bool {
        self.sort()
            .is_none_or(|sort| sort.column == "0" && !sort.desc)
    }

    /// The row the cursor is on, for the renderer to scroll to.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn pick_view(&mut self, tab: usize) {
        self.cancel();
        if tab != self.tab() {
            self.show(tab);
        }
    }

    pub fn pick_split(&mut self, at: usize) {
        self.cancel();
        if self.view == ChecksViewName::Commands {
            self.group_by(at);
        } else {
            self.split = SplitBy::ALL.get(at).copied().unwrap_or(self.split);
        }
    }

    fn group_by(&mut self, at: usize) {
        if GROUPINGS.get(at).is_some() {
            self.grouping = at;
            self.top();
        }
    }

    pub fn pick_window(&mut self, at: usize) {
        self.cancel();
        let picked = WINDOWS.get(at).copied();

        if let Some(window) = picked.filter(|window| *window != self.window_shown()) {
            self.window = Some(window);
            self.reset();
        }
    }

    pub fn pick_filter(&mut self, at: usize) {
        self.cancel();
        if let Some(kind) = self.kinds().get(at) {
            self.filter.kind = *kind;
            self.top();
        }
    }

    pub fn step_threshold(&mut self) {
        self.cancel();
        self.filter_key("t");
    }

    /// A click on the sorted column turns it round.
    pub fn sort_column(&mut self, at: usize) {
        self.cancel();
        let Some(model) = self.slot.model() else {
            return;
        };
        let columns = columns(model);
        let Some(column) = columns.get(at) else {
            return;
        };
        let desc = match self.sort() {
            Some(sort) if sort.column == column.id => !sort.desc,
            _ => natural_desc(column),
        };
        let next = SortState {
            column: column.id,
            desc,
        };

        self.sorts.insert(self.view.as_str(), Some(next));
        self.follow();
    }

    pub fn select(&mut self, id: &str) {
        self.cancel();
        let rows = self.rows();

        if let Some(at) = rows.iter().position(|row| row.key == id) {
            self.cursor = at;
            self.settle(&rows);
        }
    }

    /// A row's button: the same as its key on that row.
    pub fn act(&mut self, id: &str, act: CheckAct) {
        self.select(id);
        if self.selected.as_deref() == Some(id) {
            self.press(act.key());
        }
    }

    pub fn answer(&mut self, yes: bool) {
        if self.confirm.is_some() {
            self.press(if yes { "y" } else { "n" });
        }
    }

    fn cancel(&mut self) {
        if self.confirm.take().is_some() {
            self.message.clear();
        }
    }

    /// The queue's trends, else the picked target's.
    fn graphs_shown(&self, model: Option<&Checks>, rows: &[ChecksRow]) -> Option<Vec<Graph>> {
        model
            .and_then(|model| model.trends.as_ref())
            .map(|found| graphs(&titled_trends(found, &self.labels), self.split))
            .or_else(|| {
                let row = rows.get(self.cursor)?;

                row.series
                    .as_ref()
                    .map(target_graphs)
                    .or_else(|| row.spread.as_ref().map(spread_graphs))
            })
    }

    fn command_column(&self, model: Option<&Checks>) -> Option<usize> {
        let named = matches!(
            self.view,
            ChecksViewName::Queue | ChecksViewName::Runs | ChecksViewName::Commands
        );

        model
            .filter(|_| named)?
            .columns
            .iter()
            .position(|column| column.label == "command")
    }

    /// The choices of the split or grouping toggle, and the one picked.
    fn toggle(&self, model: Option<&Checks>) -> (&'static [&'static str], Option<usize>) {
        if self.view == ChecksViewName::Commands {
            return (GROUPING_LABELS, model.map(|_| self.grouping));
        }
        let split = model
            .and_then(|model| model.trends.as_ref())
            .and_then(|_| SplitBy::ALL.iter().position(|by| *by == self.split));

        (SPLIT_LABELS, split)
    }

    #[must_use]
    pub fn screen(&self) -> ChecksScreen {
        let model = self.slot.model();
        let rows = self.rows();
        let sort = self.sort();
        let fault = model.and_then(|model| model.fault.as_deref());

        let (splits, split) = self.toggle(model);

        ChecksScreen {
            command: self.command_column(model),
            tabs: VIEWS.map(|(_, label)| label),
            tab: self.tab(),
            window: self.windowed().then(|| {
                WINDOWS
                    .iter()
                    .position(|window| *window == self.window_shown())
                    .unwrap_or_default()
            }),
            filters: self
                .kinds()
                .iter()
                .map(|kind| (filter_label(*kind), *kind == self.filter.kind))
                .collect(),
            threshold: self
                .filter
                .next_threshold()
                .is_some()
                .then(|| self.filter.note()),
            status: model.map_or_else(String::new, |model| self.status(model, &rows)),
            message: plain(&self.message),
            fault: self
                .slot
                .error()
                .map(str::to_owned)
                .or_else(|| fault.map(plain)),
            confirming: self.confirm.as_ref().map(|kill| plain(&kill.question)),
            tiles: model
                .filter(|_| self.shows_queue())
                .map_or_else(Vec::new, |model| tiles(model, &rows)),
            graphs: self.graphs_shown(model, &rows),
            splits,
            split,
            split_leads: self.view == ChecksViewName::Commands,
            legend: model
                .and_then(|model| model.trends.as_ref())
                .map_or_else(Vec::new, |found| {
                    legend(&titled_trends(found, &self.labels), self.split)
                }),
            columns: model.map_or_else(Vec::new, |model| {
                model
                    .columns
                    .iter()
                    .zip(VALUES)
                    .map(|(column, (id, _))| CheckHead {
                        title: plain(&column.label),
                        numeric: column.numeric,
                        sorted: sort.filter(|sort| sort.column == id).map(|sort| sort.desc),
                    })
                    .collect()
            }),
            rows: rows
                .iter()
                .enumerate()
                .map(|(at, row)| CheckLine {
                    id: row.key.clone(),
                    hover: model.and_then(|model| {
                        let at = workspace_column(model)?;
                        let read = model.rows.iter().find(|read| read.key == row.key)?;
                        let name = read.cells.get(at)?;

                        (row.cells.get(at) != Some(name)).then(|| (at, plain(name)))
                    }),
                    cells: row.cells.iter().map(|cell| plain(cell)).collect(),
                    token: token(row.tone),
                    // A check that has not started is plain ink as text, and quiet as an icon.
                    icon: match row.tone {
                        ChecksTone::Plain => Token::InkMuted,
                        ChecksTone::Ok
                        | ChecksTone::Failed
                        | ChecksTone::Running
                        | ChecksTone::Warn
                        | ChecksTone::Muted
                        | ChecksTone::Unknown => token(row.tone),
                    },
                    selected: at == self.cursor,
                    acts: match (self.shows_queue(), row.running) {
                        (false, _) => RowActs::None,
                        (true, false) if self.in_queue_order() => RowActs::MoveAndKill,
                        (true, _) => RowActs::Kill,
                    },
                })
                .collect(),
            empty: match model {
                None => self
                    .slot
                    .error()
                    .is_none()
                    .then(|| "Reading\u{2026}".to_owned()),
                Some(_) => rows.is_empty().then(|| self.empty()),
            },
        }
    }

    /// Returns whether to redraw.
    pub fn set_labels(&mut self, labels: Labels) -> bool {
        let changed = self.labels != labels;
        self.labels = labels;
        if changed {
            self.follow();
        }

        changed
    }

    /// The queue's window is its graphs'; a call view has one too.
    const fn windowed(&self) -> bool {
        !matches!(self.view, ChecksViewName::Unknown)
    }

    fn status(&self, model: &Checks, rows: &[ChecksRow]) -> String {
        if self.shows_queue() {
            let running = rows.iter().filter(|row| row.running).count();
            let counts = format!(
                "{running} running · {} waiting",
                rows.len().saturating_sub(running)
            );

            return match model.clear.as_ref() {
                Some(clear) => format!("{counts} · clear ~{clear}"),
                None => counts,
            };
        }
        let failed = rows.iter().filter(|row| row.failed).count();
        if self.view == ChecksViewName::Commands {
            return format!("{} commands · {failed} with failures", rows.len());
        }
        if self.view == ChecksViewName::Targets {
            return format!(
                "{} of {} targets · {failed} with failures",
                rows.len(),
                model.rows.len()
            );
        }
        let ran = duration_text(rows.iter().filter_map(|row| row.ms).sum());
        let totals = if self.view == ChecksViewName::Runs {
            let waited: f64 = rows.iter().filter_map(waited_ms).sum();

            let rate = pass_pct(rows.iter().filter_map(outcome_of))
                .map_or_else(String::new, |pct| format!(" · {pct}% passed"));

            format!(
                "{} runs{rate} · {failed} not ok · ran {ran} · waited {}",
                rows.len(),
                duration_text(format!("{waited:.0}").parse().unwrap_or(0))
            )
        } else {
            format!("{} calls · {failed} failed · took {ran}", rows.len())
        };
        let note = self.filter.note();
        let span = match model.window.as_deref() {
            None | Some("all") => "All time".to_owned(),
            Some(window) => format!("Last {window}"),
        };
        let shown = format!("{span} · {} of {}", rows.len(), model.rows.len());

        if note.is_empty() {
            format!("{shown} · {totals}")
        } else {
            format!("{shown} · {note} · {totals}")
        }
    }

    fn empty(&self) -> String {
        let noun = match self.view {
            ChecksViewName::Queue => {
                return "No checks queued. `overbridge check <repo> -- <cmd>` queues one"
                    .to_owned();
            }
            ChecksViewName::Runs => "check runs",
            ChecksViewName::Targets => "checks with a target",
            ChecksViewName::Commands => "finished checks",
            ChecksViewName::Bash => "Bash calls",
            ChecksViewName::Repl => "REPL calls",
            ChecksViewName::Tools | ChecksViewName::Unknown => "tool calls",
        };
        let note = self.filter.note();

        match (note.is_empty(), self.view) {
            (false, _) => format!("No {noun} match {note}"),
            (true, ChecksViewName::Runs) => "No checks finished in this window".to_owned(),
            (true, ChecksViewName::Targets) => {
                "No checks with a target finished in this window".to_owned()
            }
            (true, _) => format!("No {noun} in this window"),
        }
    }
}

fn workspace_column(model: &Checks) -> Option<usize> {
    model
        .columns
        .iter()
        .position(|column| column.label == "workspace")
}

/// The row with its workspace cell, and that cell's sort text, reading as the title.
fn titled_row(mut row: ChecksRow, at: Option<usize>, labels: &Labels) -> ChecksRow {
    let Some(at) = at else {
        return row;
    };
    let Some(cell) = row.cells.get_mut(at) else {
        return row;
    };
    let title = labels.of(cell);
    if title != cell {
        *cell = title.to_owned();
        if let Some(sort) = row.sort.get_mut(at) {
            *sort = Some(ChecksSort::Text(cell.clone()));
        }
    }

    row
}

/// The series of each workspace under its title.
fn titled_trends(found: &Trends, labels: &Labels) -> Trends {
    let mut found = found.clone();
    for split in &mut found.by_workspace {
        split.label = named(labels, &split.label);
    }

    found
}

pub(crate) const fn token(tone: ChecksTone) -> Token {
    match tone {
        ChecksTone::Plain | ChecksTone::Unknown => Token::Ink,
        ChecksTone::Ok => Token::StatusDone,
        ChecksTone::Failed => Token::StatusFailed,
        ChecksTone::Running => Token::StatusRunning,
        ChecksTone::Warn => Token::StatusAttention,
        ChecksTone::Muted => Token::InkMuted,
    }
}

const fn filter_label(kind: FilterKind) -> &'static str {
    match kind {
        FilterKind::All => "All",
        FilterKind::Slow => "Slow",
        FilterKind::Failed => "Failed",
        FilterKind::Retried => "Retried",
        FilterKind::Large => "Large",
        FilterKind::Outcome => "Outcome",
    }
}

fn tiles(model: &Checks, rows: &[ChecksRow]) -> Vec<CheckTile> {
    let running = rows.iter().filter(|row| row.running).count();
    let tile = |label, value, token| CheckTile {
        label,
        value,
        token,
    };

    vec![
        tile("Running", running.to_string(), Token::StatusRunning),
        tile(
            "Waiting",
            rows.len().saturating_sub(running).to_string(),
            Token::StatusAttention,
        ),
        tile(
            "Time to clear",
            model
                .clear
                .as_ref()
                .map_or_else(|| "-".to_owned(), |clear| format!("~{clear}")),
            Token::InkBright,
        ),
    ]
}

impl Pane<ChecksScreen> for ChecksPane {
    fn title(&self) -> String {
        "checks".to_owned()
    }

    fn key(&mut self, key: &Key) -> KeyOutcome {
        if self.press(&key_name(key)) {
            KeyOutcome::Consumed
        } else {
            KeyOutcome::Ignored
        }
    }

    fn view(&mut self) -> ChecksScreen {
        self.screen()
    }
}

#[cfg(test)]
mod tests {
    use ob_action::Action;
    use ob_gui_api::Modifiers;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use crate::fetch::FetchError;

    use super::*;

    const QUEUE: &str = include_str!("../../../proto/fixtures/gui/gui-checks.queue.json");
    const RUNS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.runs.json");
    const TARGETS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.targets.json");

    const COMMANDS: &str = include_str!("../../../proto/fixtures/gui/gui-checks.commands.json");

    struct Body(&'static str);

    impl Fetch for Body {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(self.0.to_owned())
        }
    }

    struct AllTime;

    impl Fetch for AllTime {
        fn get(&self, _path: &str) -> Result<String, FetchError> {
            Ok(RUNS.replace(r#""window": "24h""#, r#""window": "all""#))
        }
    }

    fn press(pane: &mut ChecksPane, keys: &[&str]) {
        for key in keys {
            pane.key(&Key {
                name: (*key).to_owned(),
                modifiers: Modifiers::NONE,
            });
        }
    }

    fn read(body: &'static str, keys: &[&str]) -> ChecksPane {
        let mut pane = ChecksPane::new();
        pane.refresh(&Body(body));
        press(&mut pane, keys);
        pane
    }

    fn runs(keys: &[&str]) -> ChecksPane {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v"]);
        pane.refresh(&Body(RUNS));
        press(&mut pane, keys);
        pane
    }

    fn selected(pane: &ChecksPane) -> String {
        pane.screen()
            .rows
            .iter()
            .find(|row| row.selected)
            .map_or_else(String::new, |row| row.cells.join(" "))
    }

    fn message(pane: &ChecksPane) -> String {
        pane.screen().message
    }

    fn sent(pane: &mut ChecksPane) -> Option<(Action, serde_json::Value)> {
        pane.take_call()
            .map(|call| (call.action, serde_json::Value::Object(call.args)))
    }

    #[rstest]
    #[case::up("K", "up")]
    #[case::down("J", "down")]
    #[case::top("T", "top")]
    #[case::bottom("B", "bottom")]
    fn a_waiting_check_moves(#[case] key: &str, #[case] step: &str) {
        let mut pane = read(QUEUE, &["j", key]);

        assert_eq!(
            sent(&mut pane),
            Some((
                Action::CheckMove,
                serde_json::json!({"to": step, "id": "000000000002000-12.json"})
            ))
        );
    }

    #[rstest]
    #[case::running(&["K"], "A running check has already started; only waiting checks move")]
    #[case::sorted(&["j", ">", ">", "K"], "Sort by # (queue order) to move checks")]
    fn a_move_out_of_queue_order_is_refused(#[case] keys: &[&str], #[case] why: &str) {
        let mut pane = read(QUEUE, keys);

        assert_eq!((sent(&mut pane), message(&pane)), (None, why.to_owned()));
    }

    #[test]
    fn a_kill_runs_only_after_y() {
        let mut pane = read(QUEUE, &["j", "d"]);
        assert_eq!(message(&pane), "Kill dark-mode/api: cargo test -p api?");
        assert_eq!(sent(&mut pane), None);

        press(&mut pane, &["n", "y"]);
        assert_eq!(sent(&mut pane), None);

        press(&mut pane, &["d", "y"]);
        assert_eq!(
            sent(&mut pane),
            Some((
                Action::CheckKill,
                serde_json::json!({"id": "000000000002000-12.json"})
            ))
        );
        pane.posted(Ok(()));
        assert_eq!(message(&pane), "Killed dark-mode/api: cargo test -p api");
    }

    #[test]
    fn the_queue_tiles_count_running_and_waiting_apart() {
        let screen = read(QUEUE, &[]).screen();
        let tiles: Vec<_> = screen
            .tiles
            .iter()
            .take(2)
            .map(|tile| (tile.label, tile.value.as_str()))
            .collect();

        assert_eq!(tiles, [("Running", "1"), ("Waiting", "2")]);
    }

    #[test]
    fn only_a_list_of_checks_marks_its_command_column_for_icons() {
        let screen = read(QUEUE, &[]).screen();
        let command = screen.command.map(|at| screen.columns[at].title.as_str());
        let icons: Vec<_> = screen.rows.iter().map(|row| row.icon).collect();

        assert_eq!(command, Some("command"));
        assert_eq!(
            icons,
            [Token::StatusRunning, Token::InkMuted, Token::InkMuted]
        );
    }

    #[rstest]
    #[case::queue_order(&[], [RowActs::Kill, RowActs::MoveAndKill, RowActs::MoveAndKill])]
    #[case::sorted(&[">", ">"], [RowActs::Kill; 3])]
    fn only_a_waiting_check_in_queue_order_offers_moves(
        #[case] keys: &[&str],
        #[case] want: [RowActs; 3],
    ) {
        let mut offered: Vec<_> = read(QUEUE, keys)
            .screen()
            .rows
            .iter()
            .map(|row| row.acts)
            .collect();
        offered.sort_by_key(|acts| *acts == RowActs::MoveAndKill);

        assert_eq!(offered, want);
    }

    #[test]
    fn a_rows_kill_button_asks_first_and_another_click_drops_the_question() {
        let mut pane = read(QUEUE, &[]);
        let ids: Vec<_> = pane.screen().rows.into_iter().map(|row| row.id).collect();
        let [first, second, _] = &*ids else {
            panic!("three rows")
        };

        pane.act(second, CheckAct::Kill);
        assert!(pane.screen().confirming.is_some());
        pane.select(first);
        pane.answer(true);
        assert_eq!((pane.screen().confirming, sent(&mut pane)), (None, None));

        pane.act(second, CheckAct::Kill);
        pane.answer(true);
        assert_eq!(
            sent(&mut pane).map(|(action, _)| action),
            Some(Action::CheckKill)
        );
    }

    #[test]
    fn the_kill_question_keeps_its_check_when_a_move_reply_lands() {
        let mut pane = read(QUEUE, &[]);
        let id = pane
            .screen()
            .rows
            .into_iter()
            .nth(1)
            .map(|row| row.id)
            .unwrap();

        pane.act(&id, CheckAct::Kill);
        let asked = pane.screen().confirming;
        pane.posted(Ok(()));

        assert_eq!(pane.screen().confirming, asked);
    }

    #[test]
    fn new_labels_keep_the_cursor_on_the_selected_check() {
        let mut pane = runs(&[]);
        pane.handle_key("w");
        let before: Vec<_> = pane.screen().rows.into_iter().map(|row| row.id).collect();
        let picked = before.first().cloned().expect("a row");
        pane.select(&picked);
        let name = pane.screen().rows[0].cells.join(" ");

        pane.set_labels(Labels {
            labels: [("fix-login".to_owned(), "zzz".to_owned())].into(),
        });

        let screen = pane.screen();
        assert_eq!(
            screen
                .cursor
                .and_then(|at| screen.rows.get(at))
                .map(|row| row.id.clone()),
            Some(picked),
            "{name}"
        );
    }

    #[test]
    fn a_titled_workspace_shows_its_title_and_keeps_its_name_on_hover() {
        let mut pane = runs(&[]);
        pane.set_labels(Labels {
            labels: [("fix-login".to_owned(), "Fix the redirect".to_owned())].into(),
        });

        let found = pane.screen().rows.into_iter().find_map(|row| {
            let (at, name) = row.hover?;

            Some((row.cells.get(at)?.clone(), name))
        });

        assert_eq!(
            found,
            Some(("Fix the redirect".to_owned(), "fix-login".to_owned()))
        );
    }

    #[test]
    fn a_picked_window_is_read_for_the_queues_graphs() {
        let mut pane = ChecksPane::new();

        pane.pick_window(2);

        assert_eq!(
            (pane.view_key().path(), pane.take_read()),
            ("/view/checks/queue/7d".to_owned(), true)
        );
    }

    #[test]
    fn a_clicked_text_column_starts_ascending() {
        let mut pane = read(QUEUE, &[]);
        let at = pane
            .screen()
            .columns
            .iter()
            .position(|column| column.title.eq_ignore_ascii_case("workspace"))
            .unwrap();

        pane.sort_column(at);

        let sorted = pane
            .screen()
            .columns
            .get(at)
            .and_then(|column| column.sorted);
        assert_eq!(sorted, Some(false));
    }

    #[test]
    fn the_all_window_reads_as_all_time() {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v"]);
        pane.refresh(&AllTime);
        let status = pane.screen().status;

        assert!(status.starts_with("All time · 2 of 2"), "{status}");
    }

    #[test]
    fn runs_open_slowest_first_and_filter_to_the_failed() {
        let pane = runs(&[]);
        assert!(selected(&pane).contains("cargo test -p api"));

        let pane = runs(&["/", "/"]);
        assert_eq!(
            pane.screen().status,
            "Last 24h · 1 of 2 · failed · 1 runs · 1 not ok · ran 1m35s · waited 4s"
        );
    }

    #[test]
    fn the_cursor_stays_on_its_row_across_a_sort_and_a_read() {
        let mut pane = runs(&["j", "S"]);
        assert!(selected(&pane).contains("nx test web"));

        pane.refresh(&Body(RUNS));
        assert!(selected(&pane).contains("nx test web"));
    }

    #[test]
    fn the_graphs_follow_the_picked_target() {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v", "v"]);
        pane.refresh(&Body(TARGETS));
        let first_runs = |pane: &ChecksPane| {
            let screen = pane.screen();
            (
                screen.status.clone(),
                screen.graphs.map(|graphs| graphs[0].clone()),
            )
        };
        let (summary, before) = first_runs(&pane);
        press(&mut pane, &["down"]);
        let (_, after) = first_runs(&pane);

        assert_eq!(summary, "3 of 3 targets · 2 with failures");
        assert!(before.is_some() && before != after, "{before:?} {after:?}");
    }

    #[rstest]
    #[case::view(&["v"], "/view/checks/runs")]
    #[case::window(&["v", "w"], "/view/checks/runs/7d")]
    #[case::kept_across_views(&["v", "w", "v", "v", "v"], "/view/checks/bash/7d")]
    #[case::queue_key(&["w"], "/view/checks/queue/7d")]
    #[case::queue_keeps_it(&["v", "w", "v", "v", "v", "v", "v", "v"], "/view/checks/queue/7d")]
    fn a_key_chooses_what_is_read(#[case] keys: &[&str], #[case] path: &str) {
        let mut pane = ChecksPane::new();
        press(&mut pane, keys);

        assert_eq!(
            (pane.view_key().path(), pane.take_read()),
            (path.to_owned(), true)
        );
    }
    #[rstest]
    #[case::exact(&[], 2, 0)]
    #[case::close(&["b"], 1, 1)]
    #[case::target(&["b", "b"], 1, 2)]
    #[case::around(&["b", "b", "b"], 2, 0)]
    fn the_commands_view_lists_one_grouping_at_a_time(
        #[case] keys: &[&str],
        #[case] rows: usize,
        #[case] grouping: usize,
    ) {
        let mut pane = ChecksPane::new();
        press(&mut pane, &["v", "v", "v"]);
        pane.refresh(&Body(COMMANDS));
        press(&mut pane, keys);
        let screen = pane.screen();

        assert_eq!((screen.rows.len(), screen.split), (rows, Some(grouping)));
        assert_eq!(
            screen
                .graphs
                .as_ref()
                .map(|graphs| graphs.iter().map(|graph| graph.name.as_ref()).collect()),
            Some(vec!["Mean run", "p90 run", "Load", "Spread"])
        );
    }
}
