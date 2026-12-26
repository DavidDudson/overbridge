use std::cell::Cell;

use ob_checks::{ChecksMode, Controller, Source};
use ob_pane::{Flow, Input, Pane, Size};
use ob_perf::{
    COMMAND_DEFAULT, CommandSource, DENIAL_DEFAULT, DashboardExtra, DashboardView, ERROR_DEFAULT,
    ErrorsScreen, FilterNote, ListCursor, MachineFrame, PROC_DEFAULT, ProcsState, REPO_COLUMNS,
    REPO_DEFAULT, SESSIONS_CHROME, USAGE_DEFAULT, UsageFrame, UsageSnapshot, VIEW_CHROME,
    ViewFrame, WINDOWS, WORKSPACE_COLUMNS, WORKSPACE_DEFAULT, dashboard_max_offset, dashboard_view,
    list_commands, list_denials, list_errors, list_repos, list_sessions, list_usage, proc_rows,
    render_commands, render_dashboard, render_denials, render_errors, render_machine, render_procs,
    render_repos, render_sessions, render_usage,
};
use ob_table::{SortState, flip_direction, keep_selected, step_column};

use crate::views::{Views, Window};

// index of the day window
const START_WINDOW: usize = 1;
const CALLS_START_WINDOW: usize = 0;

/// How often a pane that is not the focused tab asks obd for fresh views.
const HIDDEN_POLL_MS: i64 = 30_000;

const CHECKS_POLL_MS: i64 = 1_000;

const UNREADABLE: &str = "perf views unreadable";

pub trait Host {
    fn now_ms(&self) -> i64;
    /// Asks obd to rebuild `perf.json`; `force` means now, for the user's `r`.
    ///
    /// # Errors
    ///
    /// The message when obd cannot be reached or could not build.
    fn refresh(&mut self, force: bool) -> Result<(), String>;
    fn focused(&self) -> bool;
    fn perf(&mut self) -> Option<String>;
    fn usage(&mut self) -> Option<String>;
    fn checks(&mut self) -> &mut dyn Source;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Dashboard,
    Sessions,
    Commands,
    Denials,
    Usage,
    Machine,
    Errors,
    Procs,
    Checks,
    CheckRuns,
    BashCalls,
    ReplCalls,
    ToolCalls,
}

const fn checks_mode(view: View) -> Option<ChecksMode> {
    match view {
        View::Checks => Some(ChecksMode::Queue),
        View::CheckRuns => Some(ChecksMode::Recent),
        View::BashCalls => Some(ChecksMode::BashCalls),
        View::ReplCalls => Some(ChecksMode::ReplCalls),
        View::ToolCalls => Some(ChecksMode::ToolCalls),
        View::Dashboard
        | View::Sessions
        | View::Commands
        | View::Denials
        | View::Usage
        | View::Machine
        | View::Errors
        | View::Procs => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Workspace,
    Repo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Next,
    Prev,
    Flip,
}

pub struct PerfPane<'a> {
    host: &'a mut dyn Host,
    usage: Option<UsageSnapshot>,
    expanded: Vec<String>,
    tree: bool,
    loaded: String,
    views: Views,
    empty: Window,
    window: usize,
    view: View,
    grouping: Grouping,
    selected: usize,
    /// The first row shown; the draw moves it to keep the cursor on screen.
    offset: Cell<usize>,
    scroll: usize,
    workspace_sort: Option<SortState>,
    repo_sort: Option<SortState>,
    dash_focus: Option<&'static str>,
    notice: String,
    polled_at: i64,
    checks: Controller,
    window_picked: bool,
}

impl std::fmt::Debug for PerfPane<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("PerfPane").finish_non_exhaustive()
    }
}

impl<'a> PerfPane<'a> {
    pub fn new(host: &'a mut dyn Host) -> Self {
        let polled_at = host.now_ms();
        let mut pane = Self {
            host,
            usage: None,
            expanded: Vec::new(),
            tree: false,
            loaded: String::new(),
            views: Views::default(),
            empty: Window::default(),
            window: START_WINDOW,
            view: View::Dashboard,
            grouping: Grouping::Workspace,
            selected: 0,
            offset: Cell::new(0),
            scroll: 0,
            workspace_sort: Some(WORKSPACE_DEFAULT),
            repo_sort: Some(REPO_DEFAULT),
            dash_focus: None,
            notice: String::new(),
            polled_at,
            checks: Controller::default(),
            window_picked: false,
        };

        pane.reload();

        pane
    }

    fn label(&self) -> &'static str {
        WINDOWS.get(self.window).copied().unwrap_or("all")
    }

    fn data(&self) -> &Window {
        self.views.windows.get(self.label()).unwrap_or(&self.empty)
    }

    fn dashboard(&self) -> DashboardView {
        let data = self.data();

        dashboard_view(
            &data.dashboard,
            data.workspaces.len(),
            DashboardExtra {
                sorts: &[],
                focus: self.dash_focus,
                prs: &data.prs,
                cycles: &data.cycles,
                pressure: Some(&data.pressure),
                idle: &self.views.idle,
                idle_days: self.views.idle_days,
                stages: &data.stages,
                tasks: &data.tasks,
                reclaims: &data.reclaims,
                denials: &data.denials,
                commands: &data.commands,
                now: self.host.now_ms(),
            },
        )
    }

    fn workspaces(&self) -> Vec<ob_perf::WorkspaceSummary> {
        list_sessions(&self.data().workspaces, self.workspace_sort)
    }

    fn repos(&self) -> Vec<ob_perf::RepoSummary> {
        list_repos(&self.data().repos, self.repo_sort)
    }

    /// What names each row on screen, so the cursor stays on its row across a re-sort or reload.
    fn keys(&self) -> Vec<String> {
        match (self.view, self.grouping) {
            (
                View::Checks
                | View::CheckRuns
                | View::BashCalls
                | View::ReplCalls
                | View::ToolCalls,
                _,
            ) => Vec::new(),
            (View::Commands, _) => list_commands(&self.data().commands, CommandSource::All, None)
                .into_iter()
                .map(|row| row.label)
                .collect(),
            (View::Denials, _) => list_denials(&self.data().denials, None)
                .into_iter()
                .map(|row| row.rule)
                .collect(),
            (View::Procs, _) => self.proc_rows().into_iter().map(|row| row.key).collect(),
            (View::Usage, _) => list_usage(&self.data().usage, None)
                .into_iter()
                .map(|row| row.ws)
                .collect(),
            (View::Errors, _) => list_errors(&self.data().errors, None)
                .into_iter()
                .map(|row| format!("{}\u{0}{}", row.component, row.message))
                .collect(),
            (_, Grouping::Workspace) => self.workspaces().into_iter().map(|row| row.ws).collect(),
            (_, Grouping::Repo) => self.repos().into_iter().map(|row| row.repo).collect(),
        }
    }

    fn render_usage_view(&self, size: Size) -> Vec<String> {
        let rows = list_usage(&self.data().usage, None);
        let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);

        render_usage(
            &rows,
            &UsageFrame {
                selected: cursor.selected,
                offset: cursor.offset,
                height: size.height,
                width: size.width,
                window_label: self.label(),
                window_ms: window_ms(self.label()),
                sort: Some(USAGE_DEFAULT),
                message: &self.notice,
                now: self.host.now_ms(),
                limits: self.data().limits.as_ref(),
            },
        )
    }

    fn render_machine_view(&self, size: Size) -> Vec<String> {
        render_machine(
            self.data().machine.as_ref(),
            &MachineFrame {
                height: size.height,
                width: size.width,
                window_label: self.label(),
                message: &self.notice,
                now: self.host.now_ms(),
                limit_lines: &[],
            },
        )
    }

    fn render_errors_view(&self, size: Size) -> Vec<String> {
        let rows = list_errors(&self.data().errors, None);
        let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);

        render_errors(
            &rows,
            &ErrorsScreen {
                selected: cursor.selected,
                offset: cursor.offset,
                height: size.height,
                width: size.width,
                window_label: self.label(),
                sort: Some(ERROR_DEFAULT),
                message: &self.notice,
                now: self.host.now_ms(),
            },
        )
    }

    fn next_view(&mut self) {
        self.view = match self.view {
            View::Dashboard => View::Sessions,
            View::Sessions => View::Commands,
            View::Commands => View::Denials,
            View::Denials => View::Usage,
            View::Usage => View::Machine,
            View::Machine => View::Errors,
            View::Errors => View::Procs,
            View::Procs => View::Checks,
            View::Checks => View::CheckRuns,
            View::CheckRuns => View::BashCalls,
            View::BashCalls => View::ReplCalls,
            View::ReplCalls => View::ToolCalls,
            View::ToolCalls => View::Dashboard,
        };
        self.selected = 0;
        self.scroll = 0;
        self.offset.set(0);
        self.notice.clear();

        if let Some(mode) = checks_mode(self.view) {
            let now = self.host.now_ms();

            if self.window_picked {
                self.set_checks_window();
            }
            self.checks.show(self.host.checks(), mode, now);
        }
    }

    fn step_window(&mut self) {
        self.window = self
            .window
            .saturating_add(1)
            .checked_rem(WINDOWS.len())
            .unwrap_or(0);
    }

    fn set_checks_window(&mut self) {
        let label = self.label();

        self.checks.set_window(label, window_ms(label));
    }

    fn pick_next_window(&mut self, mode: ChecksMode) {
        if !self.window_picked {
            self.window = if mode.tool().is_some() {
                CALLS_START_WINDOW
            } else {
                START_WINDOW
            };
        }
        self.step_window();
        self.window_picked = true;
        self.set_checks_window();
    }

    fn checks_key(&mut self, mode: ChecksMode, key: &str) {
        let now = self.host.now_ms();

        if key == "w" && mode != ChecksMode::Queue {
            self.pick_next_window(mode);
            self.checks.reload(self.host.checks(), now);
        } else {
            self.checks.key(self.host.checks(), key, now);
        }
    }

    fn toggle_group(&mut self, name: String) {
        if let Some(at) = self.expanded.iter().position(|open| *open == name) {
            self.expanded.remove(at);
        } else {
            self.expanded.push(name);
        }
    }

    fn procs_key(&mut self, key: &str) {
        match key {
            "t" => self.tree = !self.tree,
            " " | "space" => {
                let group = self
                    .proc_rows()
                    .get(self.selected)
                    .map(|row| row.group.clone());

                if let Some(name) = group {
                    self.toggle_group(name);
                }
            }
            other => self.list_key(other),
        }
    }

    fn list_key(&mut self, key: &str) {
        let last = self.keys().len().saturating_sub(1);

        match key {
            "j" | "down" => self.selected = self.selected.saturating_add(1).min(last),
            "k" | "up" => self.selected = self.selected.saturating_sub(1),
            "g" => self.selected = 0,
            "G" => self.selected = last,
            _ => {}
        }
    }

    /// Keeps the cursor on its row, or the nearest one left.
    fn keep_selection(&mut self, before: &[String]) {
        let key = before.get(self.selected).cloned();

        self.selected = keep_selected(&self.keys(), key.as_deref(), String::clone, self.selected);
    }

    fn reload(&mut self) {
        self.reload_usage();

        let Some(text) = self.host.perf() else {
            return;
        };

        if text == self.loaded {
            return;
        }
        let before = self.keys();

        match Views::parse(&text) {
            Ok(views) => {
                self.views = views;
                self.loaded = text;
                if self.notice.starts_with(UNREADABLE) {
                    self.notice.clear();
                }
                self.keep_selection(&before);
            }
            Err(why) => self.notice = format!("{UNREADABLE}: {why} (showing the last views)"),
        }
    }

    // a bad file keeps the last sample
    fn reload_usage(&mut self) {
        let Some(text) = self.host.usage() else {
            self.usage = None;

            return;
        };

        if let Ok(snapshot) = serde_json::from_str(&text) {
            self.usage = snapshot;
        }
    }

    fn proc_rows(&self) -> Vec<ob_perf::ProcRow> {
        proc_rows(
            self.usage.as_ref(),
            self.tree,
            &self.expanded,
            Some(PROC_DEFAULT),
        )
    }

    fn cursor(&self, count: usize, chrome: usize, height: usize) -> ListCursor {
        let selected = self.selected.min(count.saturating_sub(1));
        let body = height.saturating_sub(chrome).max(1);
        let mut offset = self.offset.get().min(selected);

        if selected >= offset.saturating_add(body) {
            offset = selected.saturating_add(1).saturating_sub(body);
        }
        self.offset.set(offset);

        ListCursor { selected, offset }
    }

    fn resort(&mut self, step: Step) {
        let before = self.keys();

        match self.grouping {
            Grouping::Workspace => {
                self.workspace_sort = moved(self.workspace_sort, &WORKSPACE_COLUMNS, step);
            }
            Grouping::Repo => self.repo_sort = moved(self.repo_sort, &REPO_COLUMNS, step),
        }
        self.keep_selection(&before);
    }

    fn dashboard_key(&mut self, key: &str, size: Size) {
        let view = self.dashboard();
        let last = dashboard_max_offset(view.lines.len(), size.height);
        let scroll = self.scroll.min(last);

        match key {
            "j" | "down" => self.scroll = scroll.saturating_add(1).min(last),
            "k" | "up" => self.scroll = scroll.saturating_sub(1),
            "g" => self.scroll = 0,
            "G" => self.scroll = last,
            "tab" | "shift-tab" => {
                let at = view
                    .tables
                    .iter()
                    .position(|table| Some(table.id) == self.dash_focus);
                let forward = key == "tab";
                let count = view.tables.len();
                let next = match (at, forward) {
                    (None, true) => 0,
                    (None | Some(0), false) => count.saturating_sub(1),
                    (Some(index), true) => index.saturating_add(1).checked_rem(count).unwrap_or(0),
                    (Some(index), false) => index.saturating_sub(1),
                };

                if let Some(table) = view.tables.get(next) {
                    self.dash_focus = Some(table.id);
                    self.scroll = table.line;
                }
            }
            "<" | "[" | ">" | "]" | "S" => {
                "this pane cannot sort a dashboard table yet".clone_into(&mut self.notice);
            }
            _ => {}
        }
    }

    fn sessions_key(&mut self, key: &str) {
        let last = self.keys().len().saturating_sub(1);

        match key {
            "j" | "down" => self.selected = self.selected.saturating_add(1).min(last),
            "k" | "up" => self.selected = self.selected.saturating_sub(1),
            "g" => self.selected = 0,
            "G" => self.selected = last,
            ">" | "]" => self.resort(Step::Next),
            "<" | "[" => self.resort(Step::Prev),
            "S" => self.resort(Step::Flip),
            "b" => {
                self.grouping = match self.grouping {
                    Grouping::Workspace => Grouping::Repo,
                    Grouping::Repo => Grouping::Workspace,
                };
                self.selected = 0;
                self.offset.set(0);
            }
            _ => {}
        }
    }
}

/// None for `all`.
fn window_ms(label: &str) -> Option<i64> {
    match label {
        "1h" => Some(3_600_000),
        "24h" => Some(86_400_000),
        "7d" => Some(604_800_000),
        _ => None,
    }
}

fn moved<T>(
    sort: Option<SortState>,
    columns: &[ob_table::Column<T>],
    step: Step,
) -> Option<SortState> {
    match step {
        Step::Next => step_column(sort, columns, true),
        Step::Prev => step_column(sort, columns, false),
        Step::Flip => flip_direction(sort, columns),
    }
}

impl Pane for PerfPane<'_> {
    fn render(&self, size: Size) -> Vec<String> {
        let frame = |sort| ViewFrame {
            height: size.height,
            width: size.width,
            window_label: self.label(),
            sort,
            message: &self.notice,
        };

        match (self.view, self.grouping) {
            (
                View::Checks
                | View::CheckRuns
                | View::BashCalls
                | View::ReplCalls
                | View::ToolCalls,
                _,
            ) => self
                .checks
                .lines(size.height, size.width, self.host.now_ms()),
            (View::Dashboard, _) => {
                let view = self.dashboard();
                let scroll = self
                    .scroll
                    .min(dashboard_max_offset(view.lines.len(), size.height));

                render_dashboard(&view.lines, scroll, &frame(None))
            }
            (View::Sessions, Grouping::Workspace) => {
                let rows = self.workspaces();
                let cursor = self.cursor(rows.len(), SESSIONS_CHROME, size.height);

                render_sessions(&rows, cursor, &frame(self.workspace_sort))
            }
            (View::Sessions, Grouping::Repo) => {
                let rows = self.repos();
                let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);

                render_repos(&rows, cursor, &frame(self.repo_sort))
            }
            (View::Commands, _) => {
                let all = &self.data().commands;
                let rows = list_commands(all, CommandSource::All, None);
                let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);
                let filter = FilterNote {
                    note: "",
                    total: all.len(),
                };

                render_commands(
                    &rows,
                    cursor,
                    &frame(Some(COMMAND_DEFAULT)),
                    CommandSource::All,
                    &filter,
                )
            }
            (View::Usage, _) => self.render_usage_view(size),
            (View::Machine, _) => self.render_machine_view(size),
            (View::Errors, _) => self.render_errors_view(size),
            (View::Procs, _) => {
                let rows = self.proc_rows();
                let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);

                render_procs(
                    &rows,
                    cursor,
                    &frame(Some(PROC_DEFAULT)),
                    &ProcsState {
                        snapshot: self.usage.as_ref(),
                        tree: self.tree,
                        now: self.host.now_ms(),
                    },
                )
            }
            (View::Denials, _) => {
                let rows = list_denials(&self.data().denials, None);
                let cursor = self.cursor(rows.len(), VIEW_CHROME, size.height);

                render_denials(
                    &rows,
                    cursor,
                    &frame(Some(DENIAL_DEFAULT)),
                    self.host.now_ms(),
                )
            }
        }
    }

    fn on_input(&mut self, input: &Input, size: Size) -> Flow {
        let Input::Key(key) = input else {
            return Flow::Stay;
        };

        if !matches!(key.as_str(), "q" | "ctrl-c" | "v")
            && let Some(mode) = checks_mode(self.view)
        {
            self.checks_key(mode, key);

            return Flow::Stay;
        }

        match key.as_str() {
            "q" | "ctrl-c" => return Flow::Quit,
            "v" => self.next_view(),
            "r" => {
                "refreshing…".clone_into(&mut self.notice);

                return Flow::Work;
            }
            "w" => {
                let before = self.keys();

                self.step_window();
                self.keep_selection(&before);
            }
            other => match self.view {
                View::Dashboard => self.dashboard_key(other, size),
                View::Sessions => self.sessions_key(other),
                View::Commands | View::Denials | View::Usage | View::Errors => {
                    self.list_key(other);
                }
                View::Procs => self.procs_key(other),
                View::Machine
                | View::Checks
                | View::CheckRuns
                | View::BashCalls
                | View::ReplCalls
                | View::ToolCalls => {}
            },
        }

        Flow::Stay
    }

    fn work(&mut self) {
        match self.host.refresh(true) {
            Ok(()) => {
                self.notice.clear();
                self.loaded.clear();
                self.reload();
            }
            Err(message) => self.notice = message,
        }
    }

    fn period_ms(&self) -> Option<i64> {
        checks_mode(self.view).map(|_| CHECKS_POLL_MS)
    }

    fn tick(&mut self) {
        let now = self.host.now_ms();

        if checks_mode(self.view).is_some() {
            if self.host.focused() {
                self.checks.tick(self.host.checks(), now);
            }

            return;
        }

        if self.host.focused() || now.saturating_sub(self.polled_at) >= HIDDEN_POLL_MS {
            self.polled_at = now;

            match self.host.refresh(false) {
                Ok(()) if !self.notice.starts_with(UNREADABLE) => self.notice.clear(),
                Ok(()) => {}
                Err(message) => self.notice = message,
            }
            self.reload();
        }
    }
}

#[cfg(test)]
mod tests;
