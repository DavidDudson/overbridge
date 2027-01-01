//! No window types. Opening a [`Tab`] reads its view off the window's thread with a [`Reader`], and the read returns to
//! [`Tabs::apply`], which keeps the model for [`Tabs::lines`]. The requests tab has its own host (`requests_host.rs`) because
//! it posts decisions.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use ob_gui_api::{Command, Key, KeyOutcome, Pane as _, Target};
use ob_gui_views::{
    ActionCall, ArmadaPane, ArmadaPanels, AuditPane, ChangelogPane, ChecksPane, Fetch as _,
    FetchError, FinishedPane, Goto, HeldPane, PerfPane, PrKind, PrsPane, ReviewTarget,
    SettingsPane, ViewKey, ViewLine, WorklistPane, read_labels,
};
use ob_proto::gui::Labels;

use crate::daemon::Daemon;
use crate::overlays::context_menu::Dropped;
use crate::terminals::ORCHESTRATOR;
use crate::top_host::Prefetched;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    /// `@work`: the tickets.
    Work,
    /// `@prs`: the reviews asked of you, behind the Reviews screen.
    Prs,
    /// `@my-prs`: your pull requests, behind the PRs screen, over the same pane as `@prs`.
    Mine,
    Running,
    /// Every repo's main CI.
    Repos,
    /// `@perf`: the review statistics.
    Perf,
    Checks,
    /// The removed workspaces.
    Finished,
    /// The automation log.
    Audit,
    /// `@armada`: the armadas and their remaining work.
    Armada,
    /// What changed, for the user and technically.
    Changelog,
    /// `config.yml` and the settings the app sets.
    Settings,
    /// The first-run pages.
    Welcome,
    Orchestrator,
}

impl Tab {
    pub(crate) const ALL: [Self; 14] = [
        Self::Work,
        Self::Prs,
        Self::Mine,
        Self::Running,
        Self::Repos,
        Self::Perf,
        Self::Checks,
        Self::Finished,
        Self::Audit,
        Self::Armada,
        Self::Changelog,
        Self::Settings,
        Self::Welcome,
        Self::Orchestrator,
    ];

    /// Whether the tab's keys go to the PR list.
    pub(crate) const fn lists_prs(self) -> bool {
        matches!(self, Self::Prs | Self::Mine)
    }

    /// The tmux tab's name.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Work => "@work",
            Self::Prs => "@prs",
            Self::Mine => "@my-prs",
            Self::Running => "@running",
            Self::Repos => "@repos",
            Self::Perf => "@perf",
            Self::Checks => "@checks",
            Self::Finished => "@finished",
            Self::Audit => "@audit",
            Self::Armada => "@armada",
            Self::Changelog => "@changelog",
            Self::Settings => "@settings",
            Self::Welcome => "@welcome",
            Self::Orchestrator => ORCHESTRATOR,
        }
    }

    const fn label(self) -> &'static str {
        match self {
            Self::Work => "Work",
            Self::Prs => "Reviews",
            Self::Mine => "PRs",
            Self::Running => "Running",
            Self::Repos => "Repos",
            Self::Perf => "Perf",
            Self::Checks => "Checks",
            Self::Finished => "Finished",
            Self::Audit => "Audit",
            Self::Armada => "Armada",
            Self::Changelog => "Changelog",
            Self::Settings => "Settings",
            Self::Welcome => "Welcome",
            Self::Orchestrator => "Orchestrator",
        }
    }

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tab| tab.name() == name)
    }

    pub(crate) fn views(self) -> Vec<ViewKey> {
        match self {
            Self::Work => vec![ViewKey::Worklist, ViewKey::Bindings],
            Self::Prs | Self::Mine => {
                vec![ViewKey::Prs(PrKind::Prs), ViewKey::Prs(PrKind::Reviews)]
            }
            Self::Finished => vec![ViewKey::Finished],
            Self::Audit => vec![ViewKey::Automation(String::new())],
            Self::Armada => vec![
                ViewKey::Armadas,
                ViewKey::Worklist,
                ViewKey::Prs(PrKind::Prs),
            ],
            Self::Repos => vec![ViewKey::Repos],
            Self::Changelog => vec![ViewKey::Releases],
            Self::Settings => vec![ViewKey::Settings, ViewKey::Repos],
            Self::Running => vec![ViewKey::Apps, ViewKey::AppsUsage],
            Self::Welcome => vec![ViewKey::Settings],
            Self::Perf | Self::Orchestrator | Self::Checks => Vec::new(),
        }
    }
}

pub(crate) fn commands() -> Vec<Command> {
    Tab::ALL
        .into_iter()
        .map(|tab| Command {
            title: format!("Tab: {} {}", tab.name(), tab.label()),
            target: Target::Tab(tab.name().to_owned()),
        })
        .collect()
}

/// Blocking: run it on a background thread.
pub(crate) struct Reader {
    key: ViewKey,
    daemon: Option<Daemon>,
}

impl Reader {
    pub(crate) const fn new(key: ViewKey, daemon: Option<Daemon>) -> Self {
        Self { key, daemon }
    }

    pub(crate) fn run(self) -> (ViewKey, Result<String, FetchError>) {
        let body = self.daemon.as_ref().map_or_else(
            || Err(FetchError::Unavailable("no server socket".to_owned())),
            |daemon| daemon.get(&self.key.path()),
        );

        (self.key, body)
    }
}

#[derive(Default)]
pub(crate) struct InitiativeMenu {
    pub(crate) open: Option<Dropped>,
    pub(crate) was_open: bool,
}

/// Tabs that only read.
#[derive(Default)]
pub(crate) struct Tabs {
    pub(crate) initiative_menu: InitiativeMenu,
    pub(crate) project_menu: InitiativeMenu,
    work: WorklistPane,
    prs: PrsPane,
    held: HeldPane,
    perf: PerfPane,
    checks: ChecksPane,
    finished: FinishedPane,
    audit: AuditPane,
    armada: ArmadaPane,
    changelog: ChangelogPane,
    settings: SettingsPane,
    pub(crate) gates: ReadGates,
}

/// One [`ReadGate`] per view, so each has at most one read in flight and one behind it, and replies land in order.
#[derive(Debug, Default)]
pub(crate) struct ReadGates(RefCell<HashMap<ViewKey, ReadGate>>);

impl ReadGates {
    pub(crate) fn begin(&self, key: &ViewKey) -> bool {
        self.0.borrow_mut().entry(key.clone()).or_default().begin()
    }

    pub(crate) fn finish(&self, key: &ViewKey) -> bool {
        self.0.borrow().get(key).is_some_and(ReadGate::finish)
    }

    /// Whether another read waits behind the one in flight, so its reply is already out of date.
    pub(crate) fn queued(&self, key: &ViewKey) -> bool {
        self.0
            .borrow()
            .get(key)
            .is_some_and(|gate| gate.again.get())
    }
}

#[derive(Debug, Default)]
pub(crate) struct ReadGate {
    busy: Cell<bool>,
    again: Cell<bool>,
}

impl ReadGate {
    pub(crate) fn begin(&self) -> bool {
        let busy = self.busy.replace(true);
        if busy {
            self.again.set(true);
        }

        !busy
    }

    pub(crate) fn finish(&self) -> bool {
        self.busy.set(false);
        self.again.replace(false)
    }
}

impl Tabs {
    /// What a window opens with: the changelog's entries and the kept armada layout.
    pub(crate) fn opened(changelog: ChangelogPane, panels: ArmadaPanels) -> Self {
        let mut tabs = Self {
            changelog,
            ..Self::default()
        };
        tabs.armada.set_panels(panels);
        tabs
    }

    pub(crate) const fn changelog_pane(&mut self) -> &mut ChangelogPane {
        &mut self.changelog
    }

    pub(crate) const fn changelog_shown(&self) -> &ChangelogPane {
        &self.changelog
    }

    pub(crate) const fn settings_pane(&mut self) -> &mut SettingsPane {
        &mut self.settings
    }

    pub(crate) const fn settings_shown(&self) -> &SettingsPane {
        &self.settings
    }

    pub(crate) const fn prompting(&self, tab: Tab) -> bool {
        (matches!(tab, Tab::Work) && self.work.prompting())
            || (tab.lists_prs() && self.prs.prompting())
    }

    pub(crate) fn prompt_key(&mut self, tab: Tab, key: &Key, typed: Option<&str>) {
        if tab.lists_prs() {
            self.prs.prompt_key(key, typed);
        } else {
            self.work.prompt_key(key, typed);
        }
    }

    pub(crate) fn binding_ran(&mut self, tab: Tab, result: Result<String, String>) {
        if tab.lists_prs() {
            self.prs.ran(result);
        } else {
            self.work.ran(result);
        }
    }

    pub(crate) fn pr_bound_keys(&self) -> Vec<(String, String)> {
        self.prs.bound_keys()
    }

    pub(crate) fn bindings_fault(&self) -> Option<String> {
        self.work.bindings_fault()
    }

    pub(crate) fn bound_keys(&self) -> Vec<(String, String)> {
        self.work.bound_keys()
    }

    /// The window chords the config adds, as (chord, label).
    pub(crate) fn window_keys(&self) -> Vec<(String, String)> {
        self.work.window_keys()
    }

    pub(crate) const fn work(&mut self) -> &mut WorklistPane {
        &mut self.work
    }

    pub(crate) const fn perf(&mut self) -> &mut PerfPane {
        &mut self.perf
    }

    pub(crate) const fn perf_shown(&self) -> &PerfPane {
        &self.perf
    }

    pub(crate) const fn audit_pane(&mut self) -> &mut AuditPane {
        &mut self.audit
    }

    pub(crate) const fn audit_shown(&self) -> &AuditPane {
        &self.audit
    }

    pub(crate) const fn armada(&mut self) -> &mut ArmadaPane {
        &mut self.armada
    }

    pub(crate) const fn armada_shown(&self) -> &ArmadaPane {
        &self.armada
    }

    pub(crate) const fn finished_pane(&mut self) -> &mut FinishedPane {
        &mut self.finished
    }

    pub(crate) const fn finished_shown(&self) -> &FinishedPane {
        &self.finished
    }

    /// Whether a view still needs the read queued behind one in flight: a tab's own views only while that tab is open.
    pub(crate) fn wants(&self, key: &ViewKey, open: Option<Tab>) -> bool {
        match key {
            ViewKey::Stats => open == Some(Tab::Perf),
            ViewKey::Finished
            | ViewKey::FinishedSummary(_)
            | ViewKey::FinishedTurns(_)
            | ViewKey::FinishedTurn(..)
            | ViewKey::FinishedDiff(_) => open == Some(Tab::Finished),
            ViewKey::Automation(_) => open == Some(Tab::Audit),
            ViewKey::Releases => open == Some(Tab::Changelog),
            ViewKey::Settings => matches!(open, Some(Tab::Settings | Tab::Welcome)),
            ViewKey::ArmadaSummary(_) => open == Some(Tab::Armada),
            ViewKey::AppsUsage => open == Some(Tab::Running),
            ViewKey::Repos => matches!(open, Some(Tab::Repos | Tab::Settings)),
            ViewKey::Checkout(_) => open == Some(Tab::Repos),
            ViewKey::Perf(window) => open == Some(Tab::Perf) && *window == self.perf.window(),
            ViewKey::CheckViews(_) => match open {
                Some(Tab::Checks) => *key == self.checks.view_key(),
                Some(Tab::Perf) => *key == self.perf.runs_key(),
                _ => false,
            },
            ViewKey::Sidebar
            | ViewKey::Departures
            | ViewKey::Labels
            | ViewKey::Armadas
            | ViewKey::Milestones
            | ViewKey::Apps
            | ViewKey::Components
            | ViewKey::Agent(_)
            | ViewKey::Top(_)
            | ViewKey::Worklist
            | ViewKey::WorklistScope(_)
            | ViewKey::Bindings
            | ViewKey::Prs(_)
            | ViewKey::Checks
            | ViewKey::Turns(_)
            | ViewKey::Requests
            | ViewKey::Proposals
            | ViewKey::Review
            | ViewKey::Held(_)
            | ViewKey::Diff(_)
            | ViewKey::DiffPanel(_)
            | ViewKey::Procs
            | ViewKey::Artifacts(_)
            | ViewKey::Artifact(..)
            | ViewKey::Thread => true,
            // the open popover or the SDK view asks for these itself
            ViewKey::Tasks(_)
            | ViewKey::Inbox(_)
            | ViewKey::Feedback(_)
            | ViewKey::WsChecks(_)
            | ViewKey::Chat(_) => false,
        }
    }

    pub(crate) fn views(&self, tab: Tab) -> Vec<ViewKey> {
        match tab {
            Tab::Perf => self.perf.view_keys().to_vec(),
            Tab::Checks => vec![self.checks.view_key()],
            Tab::Finished => self.finished.view_keys(),
            Tab::Audit => self.audit.view_keys(),
            Tab::Changelog => self.changelog.view_keys(),
            Tab::Settings => self.settings.view_keys(),
            Tab::Work => vec![self.work.view_key(), ViewKey::Bindings],
            Tab::Armada => tab
                .views()
                .into_iter()
                .chain(self.armada.summary_key())
                .collect(),
            Tab::Prs | Tab::Mine | Tab::Running | Tab::Repos | Tab::Welcome | Tab::Orchestrator => {
                tab.views()
            }
        }
    }

    /// None until the list has been read.
    pub(crate) fn url_of(&self, repo: &str, number: u64) -> Option<&str> {
        self.prs.url_of(repo, number)
    }

    pub(crate) const fn checks(&mut self) -> &mut ChecksPane {
        &mut self.checks
    }

    pub(crate) const fn checks_shown(&self) -> &ChecksPane {
        &self.checks
    }

    pub(crate) const fn checks_shows_queue(&self) -> bool {
        self.checks.shows_queue()
    }

    pub(crate) const fn take_checks_read(&mut self) -> bool {
        self.checks.take_read()
    }

    /// Names every tab's workspaces by their titles. Returns whether to redraw.
    fn label(&mut self, labels: Labels) -> bool {
        let perf = self.perf.set_labels(labels.clone());
        let checks = self.checks.set_labels(labels.clone());
        let audit = self.audit.set_labels(labels);

        perf || checks || audit
    }

    /// Returns whether to redraw.
    pub(crate) fn apply(&mut self, key: &ViewKey, body: Result<String, FetchError>) -> bool {
        let fetch = Prefetched {
            path: key.path(),
            body,
        };

        match key {
            ViewKey::Stats | ViewKey::Perf(_) | ViewKey::Procs | ViewKey::Checks => {
                self.perf.refresh(&fetch, key)
            }
            ViewKey::CheckViews(_) => {
                let checks = *key == self.checks.view_key() && self.checks.refresh(&fetch);
                // Both tabs may read the same runs.
                self.perf.refresh(&fetch, key) || checks
            }
            ViewKey::Worklist | ViewKey::WorklistScope(_) => {
                let cards = self.armada.refresh_source(&fetch, key);
                (*key == self.work.view_key() && self.work.refresh(&fetch)) || cards
            }
            ViewKey::Bindings => {
                let work = self.work.refresh_bindings(&fetch);
                self.prs.refresh_bindings(&fetch) || work
            }
            ViewKey::Prs(kind) => {
                let cards = self.armada.refresh_source(&fetch, key);
                self.prs.refresh(&fetch, *kind) || cards
            }
            ViewKey::Held(ws) => self.held.apply(ws, &fetch),
            ViewKey::Finished
            | ViewKey::FinishedSummary(_)
            | ViewKey::FinishedTurns(_)
            | ViewKey::FinishedTurn(..)
            | ViewKey::FinishedDiff(_) => self.finished.refresh(&fetch, key),
            ViewKey::Automation(_) => self.audit.refresh(&fetch, key),
            ViewKey::Armadas => self.armada.refresh(&fetch),
            ViewKey::ArmadaSummary(_) => self.armada.refresh_summary(&fetch, key),
            ViewKey::Sidebar => self.armada.refresh_source(&fetch, key),
            ViewKey::Releases => self.changelog.refresh(&fetch, key),
            ViewKey::Labels => fetch
                .body
                .ok()
                .and_then(|body| read_labels(&body))
                .is_some_and(|labels| self.label(labels)),
            ViewKey::Settings => self.settings.refresh(&fetch),
            ViewKey::Repos => self.settings.refresh_repos(&fetch),
            ViewKey::Milestones
            | ViewKey::Departures
            | ViewKey::Checkout(_)
            | ViewKey::Apps
            | ViewKey::AppsUsage
            | ViewKey::Components
            | ViewKey::Agent(_)
            | ViewKey::Top(_)
            | ViewKey::Turns(_)
            | ViewKey::Requests
            | ViewKey::Review
            | ViewKey::Proposals
            | ViewKey::Diff(_)
            | ViewKey::DiffPanel(_)
            | ViewKey::Tasks(_)
            | ViewKey::Inbox(_)
            | ViewKey::Feedback(_)
            | ViewKey::WsChecks(_)
            | ViewKey::Artifacts(_)
            | ViewKey::Artifact(..)
            | ViewKey::Thread
            | ViewKey::Chat(_) => false,
        }
    }

    pub(crate) fn take_call(&mut self) -> Option<(Tab, ActionCall)> {
        if let Some(call) = self.work.take_call() {
            return Some((Tab::Work, call));
        }

        if let Some(call) = self.perf.checks_mut().take_call() {
            return Some((Tab::Perf, call));
        }
        if let Some(call) = self.checks.take_call() {
            return Some((Tab::Checks, call));
        }
        if let Some(call) = self.armada.take_call() {
            return Some((Tab::Armada, call));
        }
        if let Some(call) = self.settings.take_call() {
            return Some((Tab::Settings, call));
        }
        self.held
            .take_call()
            .or_else(|| self.prs.take_call())
            .map(|call| (Tab::Prs, call))
    }

    /// A list read answers only the list, never a held review's write.
    pub(crate) fn refreshed(&mut self, result: Result<(), String>) {
        self.prs.posted(result.map(|()| String::new()));
    }

    pub(crate) const fn take_prs_refresh(&mut self) -> Option<PrKind> {
        self.prs.take_refresh()
    }

    pub(crate) fn take_open(&mut self) -> Option<Goto> {
        self.work
            .take_open()
            .or_else(|| self.prs.take_open())
            .or_else(|| self.armada.take_open())
    }

    pub(crate) fn review_targets(&self) -> Vec<ReviewTarget> {
        self.prs.review_targets()
    }

    pub(crate) fn want_held(&mut self) -> Option<ViewKey> {
        self.held.want(self.prs.review_workspace())
    }

    pub(crate) const fn held(&mut self) -> &mut HeldPane {
        &mut self.held
    }

    pub(crate) const fn asking(&self) -> bool {
        self.held.asking()
    }

    pub(crate) const fn prs(&self) -> &PrsPane {
        &self.prs
    }

    pub(crate) const fn prs_mut(&mut self) -> &mut PrsPane {
        &mut self.prs
    }

    pub(crate) fn work_total(&self) -> usize {
        self.work.total()
    }

    pub(crate) fn check_total(&self) -> usize {
        self.perf.checks().total()
    }

    pub(crate) fn posted(&mut self, tab: Tab, result: Result<String, String>) {
        match tab {
            Tab::Prs | Tab::Mine => {
                self.held.posted(&result);
                self.prs.posted(result);
            }
            Tab::Perf => self.perf.checks_mut().posted(result.map(drop)),
            Tab::Checks => self.checks.posted(result.map(drop)),
            Tab::Armada => self.armada.posted(result.map(drop)),
            Tab::Settings => self.settings.posted(result.map(drop)),
            Tab::Work
            | Tab::Running
            | Tab::Repos
            | Tab::Finished
            | Tab::Audit
            | Tab::Changelog
            | Tab::Welcome
            | Tab::Orchestrator => {
                self.work.posted(result.map(drop));
            }
        }
    }
    pub(crate) fn finished(&mut self, ws: &str, result: &Result<String, String>) {
        self.held.finished(ws, result);
    }

    pub(crate) fn key(&mut self, tab: Tab, key: &Key) -> KeyOutcome {
        match tab {
            Tab::Work => self.work.key(key),
            Tab::Prs => match self.held.key(key) {
                KeyOutcome::Ignored => self.prs.key(key),
                used @ KeyOutcome::Consumed => used,
            },
            Tab::Mine => self.prs.key(key),
            Tab::Perf => self.perf.key(key),
            Tab::Checks => self.checks.key(key),
            Tab::Finished => self.finished.key(key),
            Tab::Armada => self.armada.key(key),
            Tab::Changelog => self.changelog.key(key),
            Tab::Running
            | Tab::Repos
            | Tab::Audit
            | Tab::Settings
            | Tab::Welcome
            | Tab::Orchestrator => KeyOutcome::Ignored,
        }
    }

    pub(crate) fn lines(&mut self, tab: Tab) -> Vec<ViewLine> {
        match tab {
            Tab::Work => self.work.view(),
            Tab::Prs | Tab::Mine => self.prs.view(),
            Tab::Perf => self.perf.view(),
            Tab::Checks
            | Tab::Running
            | Tab::Repos
            | Tab::Finished
            | Tab::Audit
            | Tab::Armada
            | Tab::Changelog
            | Tab::Settings
            | Tab::Welcome
            | Tab::Orchestrator => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use ob_gui_views::PerfWindow;

    use ob_gui_api::Modifiers;
    use ob_gui_views::PerfView;
    use pretty_assertions::assert_eq;

    use super::*;

    const STATS: &str = include_str!("../../../proto/fixtures/gui/gui-stats.full.json");

    #[test]
    fn each_tab_is_a_palette_command_that_names_it() {
        let titles: Vec<_> = commands()
            .into_iter()
            .map(|command| command.title)
            .collect();

        assert_eq!(
            titles,
            [
                "Tab: @work Work",
                "Tab: @prs Reviews",
                "Tab: @my-prs PRs",
                "Tab: @running Running",
                "Tab: @repos Repos",
                "Tab: @perf Perf",
                "Tab: @checks Checks",
                "Tab: @finished Finished",
                "Tab: @audit Audit",
                "Tab: @armada Armada",
                "Tab: @changelog Changelog",
                "Tab: @settings Settings",
                "Tab: @welcome Welcome",
                "Tab: @root Orchestrator",
            ]
        );
        assert_eq!(
            commands().first().map(|command| command.target.clone()),
            Some(Target::Tab("@work".to_owned()))
        );
        assert_eq!(Tab::from_name("@perf"), Some(Tab::Perf));
        assert_eq!(Tab::from_name("@nope"), None);
    }

    #[test]
    fn a_read_fills_the_pane_of_the_tab_that_shows_that_view() {
        let mut tabs = Tabs::default();
        let reads = [
            (
                ViewKey::Worklist,
                include_str!("../../../proto/fixtures/gui/gui-worklist.full.json"),
                Tab::Work,
            ),
            (
                ViewKey::Prs(PrKind::Reviews),
                include_str!("../../../proto/fixtures/gui/gui-prs.reviews.json"),
                Tab::Prs,
            ),
        ];

        for (key, body, tab) in reads {
            assert!(tabs.apply(&key, Ok(body.to_owned())), "{key:?}");
            assert!(tabs.lines(tab).len() > 1, "{tab:?}");
        }
        assert_eq!(tabs.apply(&ViewKey::Requests, Ok("{}".to_owned())), false);
    }

    #[test]
    fn a_stats_read_fills_the_perf_tab_and_a_read_of_another_view_does_not() {
        let mut tabs = Tabs::default();
        tabs.perf().show(PerfView::Findings);
        assert_eq!(tabs.lines(Tab::Perf).len(), 1);

        assert!(tabs.apply(&ViewKey::Stats, Ok(STATS.to_owned())));
        assert_eq!(tabs.apply(&ViewKey::Stats, Ok(STATS.to_owned())), false);
        assert!(tabs.lines(Tab::Perf).len() > 2);
    }

    #[test]
    fn a_runs_read_fills_the_perf_view_that_shows_it() {
        let mut tabs = Tabs::default();
        tabs.perf().show(PerfView::CheckRuns);
        let key = tabs.perf_shown().runs_key();
        let runs = include_str!("../../../proto/fixtures/gui/gui-checks.runs.json");

        let wanted = [Tab::Perf, Tab::Checks].map(|tab| tabs.wants(&key, Some(tab)));
        tabs.apply(&key, Ok(runs.to_owned()));
        let rows = tabs.perf_shown().table().map(|table| table.rows.len());

        assert_eq!((wanted, rows), ([true, false], Some(2)));
    }

    #[test]
    fn the_checks_tab_reads_the_view_its_keys_chose_and_ignores_a_late_read_of_another() {
        let mut tabs = Tabs::default();
        let queue = include_str!("../../../proto/fixtures/gui/gui-checks.queue.json");
        let queue_key = ViewKey::CheckViews("queue".to_owned());

        assert!(tabs.apply(&queue_key, Ok(queue.to_owned())));
        tabs.key(
            Tab::Checks,
            &Key {
                name: "v".to_owned(),
                modifiers: Modifiers::NONE,
            },
        );

        assert_eq!(
            tabs.views(Tab::Checks),
            [ViewKey::CheckViews("runs".to_owned())]
        );
        assert_eq!(tabs.apply(&queue_key, Ok(queue.to_owned())), false);
    }

    #[test]
    fn a_read_asked_for_while_one_is_in_flight_runs_once_after_it() {
        let gate = ReadGate::default();

        assert_eq!(
            [gate.begin(), gate.begin(), gate.begin()],
            [true, false, false]
        );
        assert_eq!(gate.finish(), true);
        assert_eq!(gate.begin(), true);
        assert_eq!(gate.finish(), false);
    }

    #[test]
    fn each_view_is_gated_on_its_own() {
        let gates = ReadGates::default();
        let (stats, procs) = (ViewKey::Stats, ViewKey::Procs);

        assert_eq!(
            [
                gates.begin(&stats),
                gates.begin(&procs),
                gates.begin(&stats)
            ],
            [true, true, false]
        );
        assert_eq!([gates.finish(&stats), gates.finish(&procs)], [true, false]);
    }

    #[test]
    fn the_title_bar_totals_count_what_was_read_with_no_tab_open() {
        let mut tabs = Tabs::default();
        let reads = [
            (
                ViewKey::Worklist,
                include_str!("../../../proto/fixtures/gui/gui-worklist.full.json"),
            ),
            (
                ViewKey::Checks,
                include_str!("../../../proto/fixtures/gui/gui-check-queue.full.json"),
            ),
        ];

        for (key, body) in reads {
            tabs.apply(&key, Ok(body.to_owned()));
        }

        assert_eq!([tabs.work_total(), tabs.check_total()], [2, 3]);
    }

    #[test]
    fn a_queued_read_runs_only_while_its_tab_shows_it() {
        let tabs = Tabs::default();
        let day = ViewKey::Perf(PerfWindow::Day);
        let week = ViewKey::Perf(PerfWindow::Week);

        assert_eq!(
            [
                tabs.wants(&ViewKey::Stats, Some(Tab::Perf)),
                tabs.wants(&ViewKey::Stats, None),
                tabs.wants(&day, Some(Tab::Perf)),
                tabs.wants(&week, Some(Tab::Perf)),
                tabs.wants(&ViewKey::Procs, None),
                tabs.wants(&ViewKey::AppsUsage, Some(Tab::Running)),
                tabs.wants(&ViewKey::AppsUsage, None),
            ],
            [true, false, true, false, true, true, false]
        );
    }

    #[test]
    fn keys_the_perf_tab_does_not_know_pass_through() {
        let mut tabs = Tabs::default();
        let key = |name: &str| Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };

        assert_eq!(tabs.key(Tab::Perf, &key("q")), KeyOutcome::Ignored);
        assert_eq!(tabs.key(Tab::Perf, &key("tab")), KeyOutcome::Consumed);
    }
}
