use std::cell::Cell;
use std::collections::BTreeMap;

use ob_checkq::ticket::file_name;
use ob_history::calls::{Call, filtered};
use ob_history::views::Tool;
use ob_table::{SortState, flip_direction, sort_rows, step_column};
use ob_termtext::strip_control;

use crate::{
    CALL_KINDS, CHECK_KINDS, CHECKS_CHROME, CallFilter, CheckRow, ChecksView, FilterKind, Move,
    MoveError, QueueData, RECENT_WINDOW_MS, RecentCheck, SHOWN_RUNS, Source, call_columns,
    call_key, criteria, filter_checks, is_queue_order, queue_columns, recent_columns, recent_key,
    render_calls, render_checks, render_recent,
};

pub const CALLS_WINDOW_MS: i64 = 60 * 60_000;

const HISTORY_POLL_MS: i64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChecksMode {
    Queue,
    Recent,
    BashCalls,
    ReplCalls,
    ToolCalls,
}

impl ChecksMode {
    #[must_use]
    pub const fn tool(self) -> Option<Tool> {
        match self {
            Self::BashCalls => Some(Tool::Bash),
            Self::ReplCalls => Some(Tool::Repl),
            Self::ToolCalls => Some(Tool::All),
            Self::Queue | Self::Recent => None,
        }
    }
}

#[derive(Debug)]
pub struct Controller {
    mode: ChecksMode,
    queue: QueueData,
    raw_runs: Vec<RecentCheck>,
    runs: Vec<RecentCheck>,
    raw_calls: Vec<Call>,
    calls: Vec<Call>,
    filter: CallFilter,
    window: Option<(&'static str, Option<i64>)>,
    sorts: BTreeMap<ChecksMode, SortState>,
    read_ms: i64,
    killing: Option<String>,
    selected: usize,
    offset: Cell<usize>,
    message: String,
}

impl Default for Controller {
    fn default() -> Self {
        let slowest = |column| SortState { column, desc: true };

        Self {
            mode: ChecksMode::Queue,
            queue: QueueData::default(),
            raw_runs: Vec::new(),
            runs: Vec::new(),
            raw_calls: Vec::new(),
            calls: Vec::new(),
            filter: CallFilter::default(),
            window: None,
            sorts: BTreeMap::from([
                (ChecksMode::Recent, slowest("run")),
                (ChecksMode::BashCalls, slowest("took")),
                (ChecksMode::ReplCalls, slowest("took")),
                (ChecksMode::ToolCalls, slowest("took")),
            ]),
            read_ms: 0,
            killing: None,
            selected: 0,
            offset: Cell::new(0),
            message: String::new(),
        }
    }
}

impl Controller {
    fn sort(&self) -> Option<SortState> {
        self.sorts.get(&self.mode).copied()
    }

    const fn len(&self) -> usize {
        match self.mode {
            ChecksMode::Queue => self.queue.rows.len(),
            ChecksMode::Recent => self.runs.len(),
            ChecksMode::BashCalls | ChecksMode::ReplCalls | ChecksMode::ToolCalls => {
                self.calls.len()
            }
        }
    }

    fn selected_key(&self) -> Option<String> {
        match self.mode {
            ChecksMode::Queue => self
                .queue
                .rows
                .get(self.selected)
                .map(|row| file_name(&row.ticket)),
            ChecksMode::Recent => self.runs.get(self.selected).map(recent_key),
            ChecksMode::BashCalls | ChecksMode::ReplCalls | ChecksMode::ToolCalls => {
                self.calls.get(self.selected).map(call_key)
            }
        }
    }

    fn position(&self, key: &str) -> Option<usize> {
        match self.mode {
            ChecksMode::Queue => self
                .queue
                .rows
                .iter()
                .position(|row| file_name(&row.ticket) == key),
            ChecksMode::Recent => self.runs.iter().position(|row| recent_key(row) == key),
            ChecksMode::BashCalls | ChecksMode::ReplCalls | ChecksMode::ToolCalls => {
                self.calls.iter().position(|row| call_key(row) == key)
            }
        }
    }

    fn since(&self, now: i64) -> i64 {
        let own = if self.mode.tool().is_some() {
            CALLS_WINDOW_MS
        } else {
            RECENT_WINDOW_MS
        };
        let back = self.window.map_or(Some(own), |(_, ms)| ms);

        back.map_or(0, |ms| now.saturating_sub(ms))
    }

    fn apply(&mut self) {
        let criteria = criteria(self.filter);

        if let Some(tool) = self.mode.tool() {
            let kept = filtered(&self.raw_calls, &criteria);
            self.calls = sort_rows(&kept, &call_columns(tool == Tool::All), self.sort());
        } else if self.mode == ChecksMode::Recent {
            let kept = filter_checks(&self.raw_runs, &criteria);
            self.runs = sort_rows(&kept, &recent_columns(), self.sort());
        }
    }

    pub fn reload(&mut self, source: &mut dyn Source, now: i64) {
        let shown = self.selected_key();

        if let Some(tool) = self.mode.tool() {
            self.raw_calls = source.calls(tool, self.since(now), now);
            self.apply();
        } else if self.mode == ChecksMode::Recent {
            self.raw_runs = source.checks(self.since(now), now);
            self.raw_runs.truncate(SHOWN_RUNS);
            self.apply();
        } else {
            self.queue = source.queue(now);
            self.queue.rows = sort_rows(&self.queue.rows, &queue_columns(), self.sort());
        }
        self.read_ms = now;

        if let Some(at) = shown.and_then(|key| self.position(&key)) {
            self.selected = at;
        }
        self.selected = self.selected.min(self.len().saturating_sub(1));
    }

    fn top(&mut self) {
        self.selected = 0;
        self.offset.set(0);
    }

    pub fn show(&mut self, source: &mut dyn Source, mode: ChecksMode, now: i64) {
        self.mode = mode;
        self.filter.kind = FilterKind::All;
        self.killing = None;
        self.message.clear();
        self.queue = QueueData::default();
        self.raw_runs.clear();
        self.runs.clear();
        self.raw_calls.clear();
        self.calls.clear();
        self.top();
        self.reload(source, now);
    }

    pub fn set_window(&mut self, label: &'static str, ms: Option<i64>) {
        self.window = Some((label, ms));
        self.raw_runs.clear();
        self.runs.clear();
        self.raw_calls.clear();
        self.calls.clear();
        self.top();
    }

    pub fn tick(&mut self, source: &mut dyn Source, now: i64) {
        if self.mode == ChecksMode::Queue || now.saturating_sub(self.read_ms) >= HISTORY_POLL_MS {
            self.reload(source, now);
        }
    }

    pub fn key(&mut self, source: &mut dyn Source, key: &str, now: i64) {
        self.message.clear();

        if let Some(name) = self.killing.take()
            && key == "y"
        {
            self.kill(source, &name, now);

            return;
        }
        let queue = self.mode == ChecksMode::Queue;

        match key {
            "j" | "down" | "k" | "up" | "g" | "G" => self.step_cursor(key),
            ">" | "]" | "<" | "[" | "S" => self.resort(source, key, now),
            "r" => self.reload(source, now),
            "/" | "t" if !queue => self.filter_key(key),
            _ if queue => self.queue_key(source, key, now),
            _ => {}
        }
    }

    fn step_cursor(&mut self, key: &str) {
        let last = self.len().saturating_sub(1);

        self.selected = match key {
            "j" | "down" => self.selected.saturating_add(1).min(last),
            "k" | "up" => self.selected.saturating_sub(1),
            "g" => 0,
            _ => last,
        };
    }

    fn queue_key(&mut self, source: &mut dyn Source, key: &str, now: i64) {
        let step = match key {
            "d" => return self.ask_kill(),
            "K" => Move::Up,
            "J" => Move::Down,
            "T" => Move::Top,
            "B" => Move::Bottom,
            _ => return,
        };

        self.move_selected(source, step, now);
    }

    fn filter_key(&mut self, key: &str) {
        if key == "/" {
            let kinds = if self.mode.tool().is_some() {
                CALL_KINDS
            } else {
                CHECK_KINDS
            };
            self.filter = self.filter.next_kind(kinds);
        } else if let Some(next) = self.filter.next_threshold() {
            self.filter = next;
        } else {
            "t sets the threshold of the slow, large and outcome filters"
                .clone_into(&mut self.message);
        }
        self.top();
        self.apply();
    }

    fn resort(&mut self, source: &mut dyn Source, key: &str, now: i64) {
        let current = self.sort();
        let next = match self.mode.tool() {
            Some(tool) => moved(current, &call_columns(tool == Tool::All), key),
            None if self.mode == ChecksMode::Recent => moved(current, &recent_columns(), key),
            None => moved(current, &queue_columns(), key),
        };

        match next {
            Some(state) => self.sorts.insert(self.mode, state),
            None => self.sorts.remove(&self.mode),
        };
        self.reload(source, now);
    }

    fn ask_kill(&mut self) {
        if let Some(row) = self.queue.rows.get(self.selected) {
            self.killing = Some(file_name(&row.ticket));
            self.message = format!(
                "Kill {}? y to confirm, any other key cancels",
                describe(row)
            );
        }
    }

    fn kill(&mut self, source: &mut dyn Source, name: &str, now: i64) {
        match source.kill_check(name) {
            Some(ticket) => {
                self.message = strip_control(&format!(
                    "Killed {}/{}: {}",
                    ticket.ws, ticket.repo, ticket.command
                ));
                self.reload(source, now);
            }
            None => "That check already finished".clone_into(&mut self.message),
        }
    }

    fn move_selected(&mut self, source: &mut dyn Source, step: Move, now: i64) {
        let running = self
            .queue
            .rows
            .get(self.selected)
            .is_some_and(|row| row.running);

        if running {
            self.message = MoveError::Running.to_string();
        } else if !is_queue_order(self.sort()) {
            "Sort by # (queue order) to move checks".clone_into(&mut self.message);
        } else if let Some(name) = self.selected_key() {
            if let Err(why) = source.move_check(&name, step) {
                self.message = why.to_string();
            }
            self.reload(source, now);
        }
    }

    #[must_use]
    pub fn lines(&self, height: usize, width: usize, now: i64) -> Vec<String> {
        let body = height.saturating_sub(CHECKS_CHROME).max(1);
        let mut offset = self.offset.get().min(self.selected);

        if self.selected >= offset.saturating_add(body) {
            offset = self.selected.saturating_add(1).saturating_sub(body);
        }
        self.offset.set(offset);

        let note = self.filter.note();
        let message = if self.message.is_empty() {
            self.queue.fault.as_deref().unwrap_or("")
        } else {
            &self.message
        };
        let view = ChecksView {
            window_label: self.window.map(|(label, _)| label),
            filter_note: &note,
            total: Some(if self.mode == ChecksMode::Recent {
                self.raw_runs.len()
            } else {
                self.raw_calls.len()
            }),
            selected: self.selected,
            offset,
            height,
            width,
            message,
            now,
            sort: self.sort(),
        };

        match self.mode.tool() {
            Some(tool) => render_calls(&self.calls, tool, &view),
            None if self.mode == ChecksMode::Recent => render_recent(&self.runs, &view),
            None => render_checks(&self.queue.rows, &view, &self.queue.estimates),
        }
    }
}

fn describe(row: &CheckRow) -> String {
    strip_control(&format!(
        "{}/{}: {}",
        row.ticket.ws, row.ticket.repo, row.ticket.command
    ))
}

fn moved<T>(
    sort: Option<SortState>,
    columns: &[ob_table::Column<T>],
    key: &str,
) -> Option<SortState> {
    match key {
        "S" => flip_direction(sort, columns),
        ">" | "]" => step_column(sort, columns, true),
        _ => step_column(sort, columns, false),
    }
}
