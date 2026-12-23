//! The pane: what it draws, what a key does and when it reads `perf.json` again (the `PerfPane` of `src/perf-run.ts`).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use ob_pane::{Flow, Input, Pane, Size};
use ob_perf::{
    COMMAND_DEFAULT, CommandSource, DENIAL_DEFAULT, DashboardExtra, DashboardView, ERROR_DEFAULT,
    ErrorsScreen, FilterNote, ListCursor, MachineFrame, PROC_DEFAULT, ProcsState, REPO_COLUMNS,
    REPO_DEFAULT, SESSIONS_CHROME, USAGE_DEFAULT, UsageFrame, UsageSnapshot, VIEW_CHROME,
    ViewFrame, WORKSPACE_COLUMNS, WORKSPACE_DEFAULT, dashboard_max_offset, dashboard_view,
    list_commands, list_denials, list_errors, list_repos, list_sessions, list_usage, proc_rows,
    render_commands, render_dashboard, render_denials, render_errors, render_machine, render_procs,
    render_repos, render_sessions, render_usage,
};
use ob_table::{SortState, flip_direction, keep_selected, step_column};

use crate::views::{Views, Window, load};

/// The windows `w` cycles through, as `perf.json` labels them.
const WINDOWS: [&str; 4] = ["1h", "24h", "7d", "all"];

/// The window the pane opens on: a day.
const START_WINDOW: usize = 1;

/// How often a pane that is not the focused tab asks obd for fresh views.
const HIDDEN_POLL_MS: i64 = 30_000;

const UNREADABLE: &str = "perf.json unreadable";

/// What the pane needs of the machine around it.
pub trait Host {
    /// Epoch milliseconds.
    fn now_ms(&self) -> i64;
    /// Ask obd to rebuild `perf.json` (`force`: now, for the user's `r`). The error is the message to show.
    ///
    /// # Errors
    ///
    /// Fails with the message when obd cannot be reached or could not build.
    fn refresh(&mut self, force: bool) -> Result<(), String>;
    /// Whether this pane's tab is the focused one.
    fn focused(&self) -> bool;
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
}

/// What a sessions row is: one workspace, or one repo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Grouping {
    Workspace,
    Repo,
}

/// How a sort key moves the sort.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    Next,
    Prev,
    Flip,
}

/// The `overbridge perf` pane.
pub struct PerfPane<'a> {
    host: &'a mut dyn Host,
    file: PathBuf,
    usage_file: PathBuf,
    usage_loaded: Option<SystemTime>,
    usage: Option<UsageSnapshot>,
    expanded: Vec<String>,
    tree: bool,
    loaded: Option<SystemTime>,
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
}

impl std::fmt::Debug for PerfPane<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("PerfPane").finish_non_exhaustive()
    }
}

impl<'a> PerfPane<'a> {
    /// A pane over `<meta>/perf.json`, showing what the file holds now.
    pub fn new(meta: &Path, host: &'a mut dyn Host) -> Self {
        let file = meta.join("perf.json");
        let usage_file = meta.join("usage.json");
        let polled_at = host.now_ms();
        let mut pane = Self {
            host,
            file,
            usage_file,
            usage_loaded: None,
            usage: None,
            expanded: Vec::new(),
            tree: false,
            loaded: None,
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

    /// What names each row of the list on screen, so the cursor stays on its row across a re-sort or a reload.
    fn keys(&self) -> Vec<String> {
        match (self.view, self.grouping) {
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

    fn toggle_group(&mut self, name: String) {
        if let Some(at) = self.expanded.iter().position(|open| *open == name) {
            self.expanded.remove(at);
        } else {
            self.expanded.push(name);
        }
    }

    /// The process view's cursor keys, `t` for every tree and space for the row's group.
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

    /// The cursor keys of the commands and denials lists.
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

    /// Rebuild the list and keep the cursor on the row it was on, or the nearest one left.
    fn keep_selection(&mut self, before: &[String]) {
        let key = before.get(self.selected).cloned();

        self.selected = keep_selected(&self.keys(), key.as_deref(), String::clone, self.selected);
    }

    /// Read `perf.json` again when the file changed.
    fn reload(&mut self) {
        self.reload_usage();

        let modified = std::fs::metadata(&self.file)
            .and_then(|meta| meta.modified())
            .ok();

        if modified.is_none() || modified == self.loaded {
            return;
        }
        let before = self.keys();

        match load(&self.file) {
            Ok(views) => {
                self.views = views;
                self.loaded = modified;
                if self.notice.starts_with(UNREADABLE) {
                    self.notice.clear();
                }
                self.keep_selection(&before);
            }
            Err(why) => self.notice = format!("{UNREADABLE}: {why} (showing the last views)"),
        }
    }

    /// Read `usage.json` again when the file changed; a bad file keeps the last sample.
    fn reload_usage(&mut self) {
        let modified = std::fs::metadata(&self.usage_file)
            .and_then(|meta| meta.modified())
            .ok();

        if modified.is_none() || modified == self.usage_loaded {
            return;
        }
        let read = std::fs::read_to_string(&self.usage_file)
            .ok()
            .and_then(|text| serde_json::from_str::<UsageSnapshot>(&text).ok());

        if let Some(snapshot) = read {
            self.usage = Some(snapshot);
        }
        self.usage_loaded = modified;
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

    /// The dashboard's scroll and table keys.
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
                "sorting a dashboard table is not in this pane yet".clone_into(&mut self.notice);
            }
            _ => {}
        }
    }

    /// The sessions list's cursor and sort keys.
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

/// How long a window is, in milliseconds; none for `all`.
fn window_ms(label: &str) -> Option<i64> {
    match label {
        "1h" => Some(3_600_000),
        "24h" => Some(86_400_000),
        "7d" => Some(604_800_000),
        _ => None,
    }
}

/// `sort` moved by one sort key over `columns`.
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

        match key.as_str() {
            "q" | "ctrl-c" => return Flow::Quit,
            "r" => {
                "reloading…".clone_into(&mut self.notice);

                return Flow::Work;
            }
            "v" => {
                self.view = match self.view {
                    View::Dashboard => View::Sessions,
                    View::Sessions => View::Commands,
                    View::Commands => View::Denials,
                    View::Denials => View::Usage,
                    View::Usage => View::Machine,
                    View::Machine => View::Errors,
                    View::Errors => View::Procs,
                    View::Procs => View::Dashboard,
                };
                self.selected = 0;
                self.scroll = 0;
                self.offset.set(0);
                self.notice.clear();
            }
            "w" => {
                let before = self.keys();

                self.window = self
                    .window
                    .saturating_add(1)
                    .checked_rem(WINDOWS.len())
                    .unwrap_or(0);
                self.keep_selection(&before);
            }
            other => match self.view {
                View::Dashboard => self.dashboard_key(other, size),
                View::Sessions => self.sessions_key(other),
                View::Commands | View::Denials | View::Usage | View::Errors => {
                    self.list_key(other);
                }
                View::Procs => self.procs_key(other),
                View::Machine => {}
            },
        }

        Flow::Stay
    }

    fn work(&mut self) {
        match self.host.refresh(true) {
            Ok(()) => {
                self.notice.clear();
                self.loaded = None;
                self.reload();
            }
            Err(message) => self.notice = message,
        }
    }

    fn tick(&mut self) {
        let now = self.host.now_ms();

        if self.host.focused() || now.saturating_sub(self.polled_at) >= HIDDEN_POLL_MS {
            self.polled_at = now;

            match self.host.refresh(false) {
                Ok(()) if !self.notice.starts_with(UNREADABLE) => self.notice.clear(),
                Ok(()) => {}
                Err(message) => self.notice = message,
            }
        }
        self.reload();
    }
}

#[cfg(test)]
mod tests;
