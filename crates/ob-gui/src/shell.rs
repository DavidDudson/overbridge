use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
#[cfg(test)]
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use crate::checks_view::{self, ChecksPick};
use crate::click_log::Press as _;
use crate::glyph_motion;
use crate::hold_banner;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, AsyncWindowContext, ClickEvent,
    ClipboardItem, Context, Deferred, Div, DragMoveEvent, Empty, Entity, FocusHandle, FontFeatures,
    IntoElement, KeyDownEvent, Render, ScrollHandle, ScrollStrategy, SharedString, Stateful,
    Subscription, Task, UniformListScrollHandle, WeakEntity, Window, deferred, div, px, rgb,
    uniform_list,
};
use gpui::{
    Focusable as _, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _,
};
use gpui_component::WindowExt as _;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{Icon, Sizable as _};
use jiff::tz::TimeZone;
use ob_action::{Action, Scope};
use ob_gui_api::control_ids::{
    ControlId, DIFF_CLOSE, DIFF_SCOPE_BRANCH, DIFF_SCOPE_TURN, DIFF_SCOPE_UNCOMMITTED,
    EMPTY_ASK_ORCHESTRATOR, EMPTY_OPEN_WORK, EMPTY_START_SUGGESTED, EMPTY_SUGGESTION,
    FINISHED_BACK, ORCHESTRATOR_SWITCH, SCREEN_FINISHED, SIDEBAR_TOGGLE, SPLIT_RESET,
    STATUS_CHANGELOG, TITLE_MILESTONES, TITLE_NEEDED, TURNS_ROW, WORKSPACE_REMOVE,
    WORKSPACE_REMOVE_OTHER,
};
use ob_gui_api::metrics::{motion, size, space, text};
use ob_gui_api::{
    Activity, Card, HoldWait, Key, KeyOutcome, Modifiers, Pane as _, Row, Size, Target, Theme,
    Token, key_name,
};
use ob_gui_chat::ChatSection;
use ob_gui_diff::{CodeRef, CommitRange, PatchAction};
use ob_gui_diff_gpui::{DiffPane, Effect, Mode, OnPick, Pick, SCOPES, scope_label};
use ob_gui_fixture::Scenario;
use ob_gui_views::{
    ActionCall, FetchError, Goto, GuiViewsSection, PerfView, PerfWindow, TableSort, TopView,
    TurnsIntent, ViewLine, armada_pause_call, silence_on_call, start_call, std_duration, thaw_call,
};
use ob_proto::gui::{AgentSettings, LocalWork, WorkRow};
use ob_terminal_gpui::{PaneKind, session_id};

use crate::actions::{self, Actions, DOWN};
use crate::agent_heading::AgentHeading;
use crate::agent_usage_view::{OnUsage, UsageInput};
use crate::app_log;
use crate::armadas;
use crate::audit_view;
use crate::bench::Usage;
use crate::card_menu::pull_request;
use crate::chords::{
    CHORDS, TabMove, is_close_tab, is_full_diff, is_help, is_leave, is_next_needed,
    is_next_waiting, is_open_editor, is_resume, is_save, is_settings, is_toggle_agent,
    is_toggle_artifacts, is_toggle_composer, is_toggle_diff, is_toggle_perf, is_toggle_review,
    is_toggle_shell, is_toggle_top, is_toggle_turns, is_zoom_side, plain_alt, requests_refused,
    tab_move, under_agent,
};
use crate::click_log;
use crate::composer_host::{ComposerHost, Composers, Send};
use crate::controller::{Controller, DIFF_KEY, OPEN_PALETTE, Outcome, SHELL_KEY};
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::view_header::{ViewHeader, button_width};
use crate::daemon::{self, Daemon};
use crate::diff_column::{DiffColumn, HeaderRoom, Placement, Width};
use crate::diffs::{Diffs, Loaded, Loader, Patched};
use crate::disconnected_banner::{Banner, banner};
use crate::empty_state;
use crate::finished_release;
use crate::finished_view;
use crate::fonts::{self, Typeset as _};
use crate::frame_stats::FrameStats;
use crate::full_diff::{self, read_label};
use crate::indicators;
use crate::key_groups::Place;
use crate::layout::{Column, Layout, diff_files, layout, running_panel};
use crate::layout::{Shows, Split};
use crate::layout_file::{self, DiffLayout, Saved};
use crate::lines_view;
use crate::lucide::Lucide;
use crate::milestones;
use crate::milestones_view;
use crate::more_menu;
use crate::needed::{self, Needed, Spot};
use crate::needed_view;
use crate::options::Options;
use crate::orchestrator;
use crate::orchestrator_thread::{Answering, OrchestratorThread, Press};
use crate::overlays::command_palette::{self, CommandPalette};
use crate::overlays::context_menu::{Entry, Item};
use crate::overlays::popover::{Input, Target as Hung};
use crate::overlays::shortcuts::Shortcuts;
use crate::overlays::tooltip::Tooltip;
use crate::palette_model::{self, Choice};
use crate::pane_frame::PaneFrame;
use crate::panel::Panel;
use crate::perf_view;
use crate::pr_header;
use crate::pr_log;
use crate::proposals_host::ProposalsHost;
use crate::rail;
use crate::removal;
use crate::removal_view;
use crate::repos_view::ReposScreen;
use crate::requests_host::{Job, RequestsHost};
use crate::requests_view;
use crate::running::{self, Destination};
use crate::running_view::{self, RunningScreen};
use crate::screens::{self, SCREENS, Screen};
#[cfg(test)]
use crate::server_link::ServerLink;
use crate::server_log;
use crate::sidebar::view_caption;
use crate::sides::{Content, Side, Sides};
use crate::status_bar::{self, Server, StatusBar, StatusFacts};
use crate::tab_strip::TabItem;
use crate::table_view;
use crate::tabs::{Reader, Tab, Tabs};
use crate::terminals::{ORCHESTRATOR, Terminals, root_from, split_target};
use crate::title_bar::TitleBar;
use crate::top_host::Click;
use crate::top_host::TopHost;
use crate::top_keys::{self, Pressed};
use crate::top_state::{TopState, TurnsKeys};
use crate::top_view;
use crate::turns_host::TurnsHost;
#[cfg(test)]
use crate::worker::Link;
use crate::worker::{self, Event, Settings, open_link};
use crate::workspace_list::{self, ListState, Shown};
use crate::{component_gallery, gallery, kit, stub};
use ob_gui_views::{PrKind, ViewKey};
use panes_host::Revival;

#[cfg(not(test))]
use crate::worker::start as start_link;

#[cfg(test)]
const fn start_link(_: Option<&str>, _: &Settings) -> Option<Link> {
    None
}

const PAD: f32 = 8.0;
const NO_ORCHESTRATOR: &str = "No orchestrator terminal to answer in";
const SCOPE_CONTROLS: [ControlId; SCOPES.len()] =
    [DIFF_SCOPE_BRANCH, DIFF_SCOPE_UNCOMMITTED, DIFF_SCOPE_TURN];
const PERF_REFRESH: &str = "/refresh/perf?force=1&async=1";
const RECENTS: usize = 5;
pub(crate) const SHORTCUTS: &str = "app/shortcuts";
const SHEET_STEP: f32 = 60.0;
const DIFF_HEADER: u16 = size::PANE_HEADER;
const BENEATH: f32 = 0.4;
const ASK_BENEATH: u16 = 2 * size::PANE_HEADER;

#[path = "act_dialogs.rs"]
mod act_dialogs;
#[path = "agent_start.rs"]
mod agent_start;
#[path = "agent_start_glue.rs"]
mod agent_start_glue;
#[path = "armada_host.rs"]
mod armada_host;
#[path = "armada_sidebar.rs"]
mod armada_sidebar;
#[path = "artifacts_host.rs"]
mod artifacts_host;
#[path = "browser_host.rs"]
mod browser_host;
#[path = "changelog_host.rs"]
mod changelog_host;
#[path = "changes_host.rs"]
mod changes_host;
#[path = "chords_host.rs"]
mod chords_host;
#[path = "content_host.rs"]
mod content_host;
#[path = "diff_area.rs"]
mod diff_area;
#[path = "diff_header.rs"]
mod diff_header;
#[path = "feedback_host.rs"]
mod feedback_host;
#[path = "findings_glue.rs"]
mod findings_glue;
#[path = "findings_host.rs"]
mod findings_host;
#[path = "finish_bar.rs"]
mod finish_bar;
#[path = "finished_diff_host.rs"]
mod finished_diff_host;
#[path = "finished_glue.rs"]
mod finished_glue;
#[path = "finished_host.rs"]
mod finished_host;
#[path = "focus_host.rs"]
mod focus_host;
#[path = "header_host.rs"]
mod header_host;
#[path = "header_row.rs"]
mod header_row;
#[path = "inbox_host.rs"]
mod inbox_host;
#[path = "layout_switch.rs"]
mod layout_switch;
#[path = "link_glue.rs"]
mod link_glue;
#[path = "link_host.rs"]
mod link_host;
#[path = "list_search.rs"]
mod list_search;
#[path = "more_host.rs"]
mod more_host;
#[path = "new_workspace.rs"]
mod new_workspace;
#[path = "output_side.rs"]
pub(crate) mod output_side;
#[path = "panel_glue.rs"]
mod panel_glue;
#[path = "panel_host.rs"]
mod panel_host;
#[path = "panes_host.rs"]
mod panes_host;
#[path = "pending_side.rs"]
mod pending_side;
#[path = "popout_host.rs"]
mod popout_host;
#[path = "popover_glue.rs"]
mod popover_glue;
#[path = "popover_host.rs"]
mod popover_host;
#[path = "probe_host.rs"]
mod probe_host;
#[path = "proposals_side.rs"]
mod proposals_side;
#[path = "reach_host.rs"]
mod reach_host;
#[path = "repos_host.rs"]
mod repos_host;
#[path = "requests_side.rs"]
mod requests_side;
#[path = "review_agent.rs"]
mod review_agent;
#[path = "review_brief.rs"]
mod review_brief;
#[path = "review_sidebar.rs"]
mod review_sidebar;
#[path = "reviews_host.rs"]
mod reviews_host;
#[path = "screensaver_host.rs"]
mod screensaver_host;
#[path = "sdk_jump.rs"]
pub(crate) mod sdk_jump;
#[path = "sdk_view.rs"]
mod sdk_view;
#[path = "settings_host.rs"]
mod settings_host;
#[path = "shell_chrome.rs"]
mod shell_chrome;
#[path = "shell_window.rs"]
mod shell_window;
#[path = "split_view.rs"]
mod split_view;
#[path = "top_panels.rs"]
mod top_panels;
#[path = "view_mode_host.rs"]
mod view_mode_host;
#[path = "welcome_host.rs"]
mod welcome_host;
#[path = "work_host.rs"]
mod work_host;
use diff_area::DiffArea;
use diff_header::DiffHeader;
use header_host::HeaderHost;
use header_row::HeaderRow;
use more_host::MoreHost;
use reviews_host::ReviewsHost;
use shell_chrome::{Layers, Menus, Reports, Scrolls};
use shell_window::{Frames, Launched, WindowState};
use top_panels::TopPanels;
use work_host::WorkHost;

const APP_LIMIT: Duration = Duration::from_secs(60);
const LOCAL_READ: Duration = Duration::from_secs(60);
const REMOVAL_LIMIT: Duration = Duration::from_secs(610);
const MENU_READ: Duration = Duration::from_secs(40);
const SETTLE: Duration = Duration::from_secs(3);
/// Wait after the idle hold before a bench run prints, so the sampler's last reading finds the process alive.
const REPORT_GRACE: Duration = Duration::from_secs(5);
/// How long a bench visit keeps a workspace shown, so its reads answer and its frames are drawn.
const VISIT_HOLD: Duration = Duration::from_millis(150);
/// Long enough for a screen's read, or a terminal's replay, to draw.
const SCREEN_HOLD: Duration = Duration::from_secs(1);
/// Shell panes the bench opens and holds live at once.
const BENCH_TERMINALS: usize = 8;

const MERGE_TIMEOUT: Duration = Duration::from_secs(610);

fn merge_actions(root: &Path, sock: Option<&Path>) -> Actions {
    let daemon = sock.map(|sock| Daemon::new(sock.to_owned(), MERGE_TIMEOUT));
    Actions::new(root.to_owned(), daemon)
}

/// A removal ends when its card goes, or shows an error it did not have when asked.
fn still_leaving(listed: &[Card], ws: &str, before: &mut Option<String>) -> bool {
    let Some(card) = listed.iter().find(|card| card.ws == ws) else {
        return false;
    };
    let error = &card.face.remove_error;
    if error.is_none() {
        *before = None;
        return true;
    }
    error == before
}

/// `None` when the shell is gone.
fn load_task(loader: Option<Loader>, cx: &AsyncApp) -> Task<Option<Result<Loaded, String>>> {
    cx.background_executor()
        .spawn(async move { loader.map(|loader| loader.load()) })
}

fn local_task(daemon: Daemon, ws: String, cx: &AsyncApp) -> Task<Result<LocalWork, String>> {
    cx.background_executor()
        .spawn(async move { removal::read(&daemon.within(LOCAL_READ), &ws) })
}
/// False once the shell is gone.
fn show_loaded(
    shell: &WeakEntity<Shell>,
    name: &str,
    loaded: Option<Result<Loaded, String>>,
    cx: &mut AsyncApp,
) -> bool {
    loaded.is_some_and(|loaded| {
        shell
            .update(cx, |shell, cx| shell.follow_loaded(name, loaded, cx))
            .is_ok()
    })
}

fn theme_task(
    changes: Option<async_channel::Receiver<Theme>>,
    cx: &Context<'_, Shell>,
) -> Option<Task<()>> {
    changes.map(|changes| watch_themes(changes, cx))
}

fn watch_themes(changes: async_channel::Receiver<Theme>, cx: &Context<'_, Shell>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        while let Ok(theme) = changes.recv().await {
            if this
                .update(cx, |shell, cx| shell.apply_theme(theme, cx))
                .is_err()
            {
                break;
            }
        }
    })
}

fn listen(events: async_channel::Receiver<Event>, cx: &Context<'_, Shell>) -> Task<()> {
    cx.spawn(async move |this, cx| {
        while let Ok(event) = events.recv().await {
            let sent = this.update(cx, |shell, cx| shell.on_event(event, cx));
            if sent.is_err() {
                break;
            }
        }
    })
}

pub(crate) struct Launch {
    pub(crate) started: Instant,
    pub(crate) options: Options,
    pub(crate) theme: Theme,
    pub(crate) settings: Settings,
    /// Set when `OB_GUI_STUB` or `--demo` asked for one.
    pub(crate) stub: Option<ob_gui_fixture::Server>,
    pub(crate) theme_changes: Option<async_channel::Receiver<Theme>>,
}

/// What the shell draws over the focused tab's pane.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Review,
    Composer,
    Tab(Tab),
}

impl Overlay {
    const fn covers(self) -> bool {
        !matches!(self, Self::None)
    }
}

struct PaletteState {
    choices: BTreeMap<String, Choice>,
    _picked: Subscription,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Closed,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    None,
    Gallery,
    Shortcuts,
}

#[derive(Default)]
struct Removals {
    reading: Option<String>,
    leaving: HashMap<String, Option<String>>,
}

/// What a drag of the main split's divider carries.
struct SplitDrag;

pub(crate) struct Shell {
    launched: Launched,
    controller: Controller,
    layers: Layers,
    reports: Reports,
    menus: Menus,
    scrolls: Scrolls,
    reviews: ReviewsHost,
    removals: Removals,
    window: WindowState,
    frames: Frames,
    tops: TopPanels,
    link: link_host::LinkHost,
    running: RunningScreen,
    repos: ReposScreen,
    panes: panes_host::PanesHost,
    diff: DiffArea,
    requests: RequestsHost,
    asks: requests_side::RequestsSide,
    proposals: ProposalsHost,
    changes: proposals_side::ProposalsSide,
    pending: pending_side::PendingSide,
    header: HeaderHost,
    artifacts: artifacts_host::ArtifactsHost,
    findings: findings_host::FindingsHost,
    browser: browser_host::BrowserHost,
    popouts: popout_host::Popouts,
    header_row: HeaderRow,
    heading: AgentHeading,
    screensaver: screensaver_host::ScreensaverHost,
    pub(crate) thread: OrchestratorThread,
    /// The composer exists only when it is enabled.
    chat: ChatSection,
    sdk: sdk_view::SdkViews,
    output: output_side::OutputSide,
    reach: reach_host::Reach,
    tabs: Tabs,
    changelog: changelog_host::State,
    settings_screen: settings_host::State,
    welcome: welcome_host::State,
    work: WorkHost,
    search: list_search::ListSearch,
    finished: finished_host::FinishedFind,
    composers: Composers,
    contents: content_host::ContentReads,
    inbox: inbox_host::InboxHost,
    feedback: feedback_host::FeedbackHost,
    more: MoreHost,
}

/// A stub window shows the same layout on every machine, and a test never reads the real one.
fn kept_layout(stub: bool, root: &Path) -> Saved {
    if stub || cfg!(test) {
        Saved::default()
    } else {
        layout_file::load(root)
    }
}

fn chat_section(sock: Option<&Path>) -> ChatSection {
    sock.map_or_else(ChatSection::default, worker::load_chat)
}

/// A stub server is added once everything that borrows it is built.
fn reaching(root: &Path, launch: &Launch) -> reach_host::Reach {
    let daemon = request_daemon(&launch.settings);
    reach_host::Reach::new(root, daemon, launch.stub.is_some())
}

fn opened_layout(root: &Path, launch: &Launch) -> (Saved, ChatSection, sdk_view::SdkViews) {
    let saved = kept_layout(launch.stub.is_some(), root);
    let chat = chat_section(launch.settings.sock.as_deref());
    let stubbed = launch.stub.as_ref().map(ob_gui_fixture::Server::scenario);
    let sdk = sdk_view::SdkViews::opened(&chat, stubbed, &saved.sdk);

    (saved, chat, sdk)
}

fn window_terminals(root: PathBuf, launch: &Launch, section: &GuiViewsSection) -> Terminals {
    let mut terminals = Terminals::new(root, launch.theme.clone());
    terminals.configure(section, launch.settings.sock.as_deref());
    // `bench` measures panes against the host its script starts
    if let Some(stub) = launch
        .stub
        .as_ref()
        .filter(|stub| stub.scenario() != Scenario::Bench)
    {
        terminals.use_host(stub.session_sock());
    }

    terminals
}

impl Shell {
    pub(crate) fn new(
        launch: Launch,
        controller: Controller,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> Self {
        let root = root_from(|name| std::env::var(name).ok());
        let keep = launch.stub.is_none() && !cfg!(test);
        let (entries, changelog) = changelog_host::load(&root, keep);
        let focus_channel = focus_host::FocusChannel::new(launch.stub.is_some(), &root);
        let section = animated_section(&launch, window, cx);
        let reach = reaching(&root, &launch);
        let (saved, chat, sdk) = opened_layout(&root, &launch);
        Self {
            panes: panes_host::PanesHost::new(sdk.hold_all(window_terminals(
                root.clone(),
                &launch,
                &section,
            ))),
            work: WorkHost::new(window, cx),
            search: list_search::ListSearch::new(window, cx),
            finished: finished_host::FinishedFind::new(window, cx),
            link: link_host::LinkHost::new(
                launch.settings.sock.as_deref(),
                link_glue::listening(&launch.settings, cx),
                focus_channel,
            ),
            running: RunningScreen::default(),
            repos: ReposScreen::default(),
            layers: Layers::default(),
            reports: Reports::default(),
            menus: Menus::default(),
            scrolls: Scrolls::default(),
            requests: requests_host(&root, reach.daemon.clone(), launch.stub.as_ref()),
            proposals: proposals_host(&root, reach.daemon.clone(), launch.stub.as_ref()),
            asks: requests_side::RequestsSide::default(),
            frames: Frames {
                started: launch.started,
                reported: false,
                stats: FrameStats::default(),
                bench: None,
                perf_widgets: perf_view::Widgets::new(Self::perf_filter_field(window, cx)),
            },
            changes: proposals_side::ProposalsSide::default(),
            pending: pending_side::PendingSide::default(),
            output: output_side::OutputSide::default(),
            reviews: ReviewsHost::new(
                root.clone(),
                reach.daemon.clone(),
                keep.then(|| root.clone()),
            ),
            header: HeaderHost::default(),
            artifacts: artifacts_host::ArtifactsHost::default(),
            findings: findings_host::FindingsHost::default(),
            browser: browser_host::BrowserHost::new(saved.page),
            popouts: popout_host::Popouts::default(),
            header_row: HeaderRow::default(),
            heading: AgentHeading::default(),
            screensaver: screensaver_host::ScreensaverHost::new(&launch.settings, window, cx),
            thread: OrchestratorThread::default(),
            chat,
            sdk,
            composers: Composers::default(),
            diff: DiffArea::new(
                capped_diffs(&root, &launch.theme, reach.daemon.clone(), section.pane_cap),
                DiffColumn::new(&saved),
                DiffHeader::new(saved.view),
            ),
            welcome: welcome_host::State::load(&root, keep),
            tabs: Tabs::opened(entries, saved.armada),
            changelog,
            settings_screen: settings_host::State::new(window, cx),
            more: MoreHost::default(),
            contents: content_host::ContentReads::default(),
            inbox: inbox_host::InboxHost::default(),
            feedback: feedback_host::FeedbackHost::default(),
            window: WindowState {
                handle: window.window_handle(),
                focus,
                title: String::new(),
                _theme_task: theme_task(launch.theme_changes, cx),
            },
            controller,
            launched: Launched {
                options: launch.options,
                theme: launch.theme,
                settings: launch.settings,
                section,
                root,
            },
            removals: Removals::default(),
            tops: TopPanels::default(),
            reach: reach.with_stub(launch.stub),
        }
    }

    fn kind_of(&self, workspace: &str) -> PaneKind {
        let beside = split_view::split_sides(self).is_some_and(|sides| sides.shows(Content::Shell));
        self.panes.kind_of(workspace, beside)
    }

    fn shell_chord(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !split_view::focus_shell_side(self, window, cx) {
            self.reveal_agent();
            if split_view::split_sides(self).is_none_or(|sides| sides.shows(Content::Claude)) {
                self.toggle_shell();
            }
            self.focus_tab(window, cx);
        }
    }

    fn toggle_shell(&mut self) {
        self.leave_orchestrator();
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.panes.toggle_shell(workspace);
    }

    /// `OB_GUI_EDIT` is `path[:line]`.
    fn open_editor(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let Some(target) = std::env::var("OB_GUI_EDIT")
            .ok()
            .filter(|text| !text.is_empty())
        else {
            return;
        };
        let (file, line) = split_target(&target);
        self.start_editor(&workspace, (&file, line), window, cx);
    }

    /// False when the editor did not start.
    fn start_editor(
        &mut self,
        workspace: &str,
        (file, line): (&Path, Option<u32>),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.uncover();
        if let Err(message) = self.panes.open_editor(workspace, (file, line), cx) {
            self.report(format!(
                "Editor {} did not start: {message}",
                file.display()
            ));
            return false;
        }
        split_view::make_room_for_editor(self, cx);
        self.focus_tab(window, cx);
        true
    }

    /// The diff comes back reloaded when the editor exits.
    fn edit_from_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((file, line)) = self.diff.edit_request.take() else {
            return;
        };
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.diff.over.back.contains_key(&workspace) {
            self.reports.notice = Some("Close the open editor first".to_owned());
            return;
        }
        let Some(path) = self.diff.diffs.file_path(&workspace, file) else {
            return;
        };
        let line = line.and_then(|number| u32::try_from(number).ok());
        self.edit_over_diff(workspace, (&path, line), window, cx);
    }

    /// The editor takes the diff's place, and the diff comes back when it exits.
    fn edit_over_diff(
        &mut self,
        workspace: String,
        (path, line): (&Path, Option<u32>),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let back = DiffReturn {
            pane: self.placement(&workspace) == Placement::Full,
            full: self.diff.over.full.take().is_some(),
        };
        self.diff.column.close_full(&workspace);
        if self.start_editor(&workspace, (path, line), window, cx) {
            self.layers.overlay = Overlay::None;
            self.diff.over.back.insert(workspace, back);
        } else {
            if back.pane {
                self.diff.column.open_full(&workspace);
            }
            if back.full {
                self.diff.over.full = Some(workspace);
            }
        }
    }

    fn close_finished_editor(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.panes.close_finished_editor(&workspace) {
            self.diff.column.read = None;
            let back = self.diff.over.back.remove(&workspace);
            if back.is_some_and(|back| back.pane) {
                self.reopen_diff(&workspace, window, cx);
            } else {
                self.focus_tab(window, cx);
            }
            if back.is_some_and(|back| back.full) {
                self.open_full_diff(window, cx);
            }
        }
    }

    /// Reloaded so it holds what the editor saved.
    fn reopen_diff(&mut self, workspace: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.diff.clear_errors();
        self.start_open(workspace.to_owned(), Opening::Editor, cx);
        self.diff.column.open_full(workspace);
        window.focus(&self.window.focus, cx);
    }

    /// Shows the pane at once and reads its files off the UI thread.
    fn start_open(&mut self, ws: String, from: Opening, cx: &Context<'_, Self>) {
        self.diff.diffs.ensure(&ws);
        // A pick still loading is what the pane opens on.
        let (loader, file) = self.diff.over.switches.get(&ws).map_or_else(
            || (self.diff.diffs.loader(&ws), None),
            |switch| (switch.loader.clone(), switch.then.file.clone()),
        );
        let pending = self.diff.over.switches.get(&ws).map(|switch| &switch.then);
        let then = Then {
            file,
            code: pending.and_then(|then| then.code.clone()),
            or_edit: pending.is_some_and(|then| then.or_edit),
            opening: Some(from),
        };
        self.start_switch(ws, loader, then, cx);
    }

    /// Undoes what opening did ahead of the read, unless the user has since moved on.
    fn open_failed(
        &mut self,
        from: Opening,
        (ws, message): (String, String),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let focused = self.controller.workspaces().focused() == Some(ws.as_str());
        let keyboard = focused && self.window.focus.is_focused(window);
        match from {
            Opening::Toggle => self.diff.error = Some((ws, message)),
            Opening::Cover => {
                if self.diff.over.full.take_if(|full| *full == ws).is_some() && keyboard {
                    self.focus_pane(window, cx);
                }
                self.report(format!("{ws}: {message}"));
            }
            Opening::Editor => {
                if focused {
                    self.diff.column.close_full(&ws);
                }
                if self.diff.over.full.take_if(|full| *full == ws).is_some() {
                    self.report(format!("{ws}: {message}"));
                }
                self.diff.error = Some((ws, message));
                if keyboard {
                    self.focus_pane(window, cx);
                }
            }
        }
    }

    /// The server says something changed, maybe a new agent under a pane whose own has exited. One check is in flight,
    /// and a change during it asks for one more.
    fn revive_agent(&mut self, cx: &Context<'_, Self>) {
        review_agent::changed(self, cx);
        let shown = self.controller.workspaces().focused();
        let Some((workspace, check)) = self.panes.revive(shown) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let running = cx.background_executor().spawn(async move { check() }).await;
            this.update(cx, |shell, cx| shell.finish_revive(&workspace, running, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn finish_revive(&mut self, workspace: &str, running: bool, cx: &mut Context<'_, Self>) {
        match self.panes.finish_revive(workspace, running, cx) {
            Revival::Replaced => cx.notify(),
            Revival::Again => self.revive_agent(cx),
            Revival::Done => {}
        }
    }

    fn session_of(&mut self, workspace: &str, cx: &mut App) -> Option<String> {
        if split_view::editor_on_screen(self, workspace)
            && let Some(id) = self.panes.top_editor(workspace)
        {
            return Some(id.clone());
        }
        let kind = split_view::tab_kind(self, workspace)?;
        self.panes.terminals.ensure(workspace, kind, cx);
        Some(session_id(workspace, kind))
    }

    fn resume_in_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !split_view::focus_shell_side(self, window, cx) {
            if split_view::split_sides(self).is_none_or(|sides| sides.shows(Content::Claude)) {
                self.panes.show_shell(workspace.clone());
            }
            self.reveal_agent();
            self.focus_tab(window, cx);
        }
        if let Err(message) = self.panes.terminals.resume_in_shell(&workspace) {
            log::warn!("resume {workspace}: {message}");
        }
    }

    fn toggle_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if pending_side::uncover(self, window, cx) {
            return;
        }
        if output_side::close(self) {
            cx.notify();
            return;
        }
        self.focus_turns(false);
        let covering = self.controller.workspaces().focused();
        if covering.is_some_and(|ws| split_view::single_side(self, ws).is_some()) {
            self.diff.column.single = None;
            self.focus_pane(window, cx);
            cx.notify();
            return;
        }
        let editing = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|workspace| self.diff.over.back.contains_key(workspace));
        if editing || split_view::diff_chord_on_sides(self, window, cx) {
            return;
        }
        self.flip_diff(cx);
        if self.diff_workspace().is_some() {
            window.focus(&self.window.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    /// The right side alone fills the split. Anything over the pane brings both sides back until it
    /// closes.
    fn right_only(&self, ws: &str) -> bool {
        self.layers.overlay == Overlay::None
            && self.diff.column.split.shows == Shows::Right
            && self.placement(ws) == Placement::Column
    }

    /// Whether the diff is the only side on screen.
    fn diff_alone(&self, ws: &str) -> bool {
        self.layers.overlay == Overlay::None
            && matches!(
                split_view::drawn_sides(self, ws).as_slice(),
                [side] if self.diff.column.sides.of(*side) == Content::Diff
            )
    }

    /// The side that holds the More menu and names the workspace.
    fn agent_side(&self) -> Side {
        self.diff
            .column
            .sides
            .side_of(Content::Claude)
            .unwrap_or(Side::Left)
    }

    fn splittable(&self) -> Option<String> {
        self.controller
            .workspaces()
            .focused()
            .filter(|_| !self.layers.overlay.covers() && self.diff.column.width() == Width::Wide)
            .map(str::to_owned)
    }

    fn show_sides(&mut self, shows: Shows, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.splittable() else {
            return;
        };
        self.focus_top(false);
        self.focus_turns(false);
        self.layers.overlay = Overlay::None;
        self.diff.column.enlarged = None;
        self.diff.column.split.shows = shows;
        match self.diff.column.sides.side_of(Content::Diff) {
            Some(diff) if !shows.includes(diff) => self.diff.column.blur(),
            Some(diff) if shows == Shows::only(diff) => self.diff.column.focus(&workspace),
            Some(_) | None => {}
        }
        if self.diff_workspace().is_some() {
            window.focus(&self.window.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn toggle_agent(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if view_mode_host::leave(self, window, cx) {
            self.show_sides(Shows::Both, window, cx);
            return;
        }
        let side = self.agent_side();
        let other = match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        if self.diff.column.split.shows.includes(side) {
            self.show_sides(Shows::only(other), window, cx);
        } else {
            self.diff.column.blur();
            self.show_sides(Shows::Both, window, cx);
        }
    }

    /// Maximizes the side with the keyboard, else the agent's.
    fn zoom_side(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if view_mode_host::leave(self, window, cx) {
            self.show_sides(Shows::Both, window, cx);
            return;
        }
        let shows = if self.diff.column.split.shows == Shows::Both {
            Shows::only(self.typing_side(window, cx))
        } else {
            Shows::Both
        };
        self.show_sides(shows, window, cx);
    }

    fn typing_side(&self, window: &Window, cx: &App) -> Side {
        let sides = self.diff.column.sides;
        if let Some(side) = sides
            .side_of(Content::Turns)
            .filter(|_| self.turns_focused())
        {
            return side;
        }
        if self.diff_workspace().is_some() {
            return sides
                .side_of(Content::Diff)
                .unwrap_or_else(|| self.agent_side());
        }
        let shell = self
            .controller
            .workspaces()
            .focused()
            .map(|ws| session_id(ws, PaneKind::Shell))
            .and_then(|id| self.panes.terminals.focus_handle(&id, cx))
            .is_some_and(|handle| handle.is_focused(window));
        sides
            .side_of(Content::Shell)
            .filter(|_| shell)
            .unwrap_or_else(|| self.agent_side())
    }

    /// A window widened onto one side leaves no typing in an unseen terminal.
    fn take_hidden_keys(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        // a one-pane window's picked side covers the terminal
        if split_view::single_side(self, &workspace).is_some() {
            if !self.window.focus.is_focused(window) {
                window.focus(&self.window.focus, cx);
            }
            return;
        }
        let both = self.diff.column.split.shows == Shows::Both
            && view_mode_host::on(self, &workspace).is_none();
        if both || self.splittable().is_none() {
            return;
        }
        let shown = split_view::sessions_shown(self, &workspace);
        let editor = self.panes.top_editor(&workspace);
        let hidden: Vec<String> = [
            session_id(&workspace, self.kind_of(&workspace)),
            session_id(&workspace, PaneKind::Shell),
        ]
        .into_iter()
        .chain(editor.cloned())
        .filter(|id| !shown.contains(id))
        .collect();
        let typing = hidden.iter().any(|id| {
            self.panes
                .terminals
                .focus_handle(id, cx)
                .is_some_and(|handle| handle.is_focused(window))
        });
        if typing {
            self.focus_tab(window, cx);
        }
    }

    /// A one-pane window's picked side gives way to whatever else is asked for.
    fn uncover(&mut self) {
        if self.diff.column.width() == Width::Narrow {
            self.diff.column.single = None;
        }
    }

    /// For what draws on the agent's side.
    fn reveal_agent(&mut self) {
        self.uncover();
        self.diff.column.enlarged = None;
        let side = self.agent_side();
        if !self.diff.column.split.shows.includes(side) {
            self.diff.column.reveal(side);
            self.diff.column.blur();
        }
    }

    /// A failed load stays as the pane's message.
    fn flip_diff(&mut self, cx: &Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.diff.clear_errors();
        let before = self.placement(&workspace);
        self.diff
            .column
            .toggle(&workspace, self.diff.column.width());
        let after = self.placement(&workspace);
        if before != after && after == Placement::Full {
            self.start_open(workspace, Opening::Toggle, cx);
        }
    }

    fn placement(&self, workspace: &str) -> Placement {
        self.diff.column.shown(workspace, self.diff.column.width())
    }

    fn diff_workspace(&self) -> Option<String> {
        let workspace = self.controller.workspaces().focused()?;
        let drawn = split_view::split_sides(self).is_none_or(|sides| sides.shows(Content::Diff))
            || self.diff.over.peek.state.open(workspace).is_some();
        ((drawn
            && self
                .diff
                .column
                .has_keyboard(workspace, self.diff.column.width()))
            || self.full_diff() == Some(workspace))
        .then(|| workspace.to_owned())
    }

    fn full_diff(&self) -> Option<&str> {
        let focused = self.controller.workspaces().focused();
        self.diff
            .over
            .full
            .as_deref()
            .filter(|workspace| focused == Some(*workspace))
    }

    fn toggle_full_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.full_diff().is_some() {
            self.close_full_diff(window, cx);
        } else {
            self.open_full_diff(window, cx);
        }
    }

    fn close_full_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.diff.over.full = None;
        self.focus_pane(window, cx);
    }

    fn open_full_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        pending_side::dismiss(self);
        output_side::close(self);
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.cover_with_diff(workspace, cx) {
            window.focus(&self.window.focus, cx);
        }
    }

    /// False when the full diff did not open.
    fn cover_with_diff(&mut self, workspace: String, cx: &Context<'_, Self>) -> bool {
        if self.diff.over.back.contains_key(&workspace) {
            return false;
        }
        if self.placement(&workspace) == Placement::Hidden {
            self.start_open(workspace.clone(), Opening::Cover, cx);
        }
        self.diff.clear_errors();
        self.layers.cover = Cover::None;
        self.diff.over.full = Some(workspace);
        true
    }

    fn leave_full_diff(&mut self, event: &KeyDownEvent) {
        if !is_full_diff(event)
            && (screens::of_key(&event.keystroke).is_some()
                || CHORDS.iter().any(|chord| (chord.matches)(event)))
        {
            self.diff.over.full = None;
        }
    }

    fn full_diff_key(
        &mut self,
        workspace: &str,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match self.diff_key(workspace, key, cx) {
            DiffKey::ToggleFull => self.close_full_diff(window, cx),
            DiffKey::Used => self.edit_from_diff(window, cx),
            DiffKey::Ignored => {
                if matches!(key.name.as_str(), "escape" | "q") && key.modifiers == Modifiers::NONE {
                    self.close_full_diff(window, cx);
                }
            }
        }
    }

    fn diff_on_screen(&self) -> Option<String> {
        let workspace = self.controller.workspaces().focused()?;
        let placement = self.placement(workspace);
        let on_a_side = split_view::split_sides(self).is_none_or(|sides| {
            sides.shows(Content::Diff)
                || placement == Placement::Full
                || self.diff.over.peek.state.open(workspace).is_some()
        });
        let on_left = split_view::split_sides(self)
            .is_some_and(|sides| sides.side_of(Content::Diff) == Some(Side::Left));
        (((placement != Placement::Hidden || on_left) && on_a_side)
            || self.full_diff() == Some(workspace))
        .then(|| workspace.to_owned())
    }

    fn load_column(&mut self, cx: &Context<'_, Self>) {
        self.reopen_evicted_diff(cx);
        let Some(workspace) = self
            .diff_on_screen()
            .filter(|ws| self.placement(ws) == Placement::Column)
            .or_else(|| changes_host::wanted(self))
        else {
            self.diff.column.read = None;
            return;
        };
        if self.diff.column.read.as_ref() == Some(&workspace) {
            return;
        }
        self.diff.column.read = Some(workspace.clone());
        self.diff.diffs.ensure(&workspace);
        self.reload_diff(workspace, cx);
    }

    /// The terminal about to be drawn may have been dropped by the cap. A slot that failed is left to the paths that
    /// retry it, so a frame never does.
    fn attach_visible_terminal(&mut self, cx: &mut Context<'_, Self>) {
        match self.layers.overlay {
            Overlay::Tab(Tab::Orchestrator) => {
                if !self.panes.terminals.has(&Terminals::orchestrator_id()) {
                    self.panes
                        .terminals
                        .ensure_orchestrator(self.reach.daemon.as_ref(), cx);
                }
                return;
            }
            Overlay::Composer
                if self
                    .controller
                    .workspaces()
                    .focused()
                    .is_some_and(|ws| self.composers.has(ws)) =>
            {
                return;
            }
            Overlay::Review | Overlay::Tab(_) => return,
            Overlay::None | Overlay::Composer => {}
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.panes
            .terminals
            .show(split_view::sessions_shown(self, &workspace));
        let kinds = split_view::terminals_shown(self, &workspace);
        self.panes.attach(workspace, kinds, cx);
    }

    /// A full pane left open on a workspace whose diff the cap dropped.
    fn reopen_evicted_diff(&mut self, cx: &Context<'_, Self>) {
        let Some(workspace) = self.diff_on_screen().filter(|workspace| {
            self.placement(workspace) == Placement::Full && !self.diff.diffs.has(workspace)
        }) else {
            return;
        };
        self.diff.diffs.ensure(&workspace);
        self.reload_diff(workspace, cx);
    }

    fn reload_diff(&mut self, workspace: String, cx: &Context<'_, Self>) {
        if !self.diff.column.begin_load(&workspace) {
            return;
        }
        let source = self.diff.diffs.loader(&workspace);
        self.diff.column.run(cx.spawn(async move |this, cx| {
            let loaded = load_task(Some(source), cx).await;
            show_loaded(&this, &workspace, loaded, cx);
            this.update(cx, |shell, cx| shell.finish_load(workspace, cx))
                .unwrap_or_default();
        }));
    }

    fn finish_load(&mut self, workspace: String, cx: &Context<'_, Self>) {
        if self.diff.column.end_load() {
            self.reload_diff(workspace, cx);
        }
    }

    fn diff_key(&mut self, workspace: &str, key: &Key, cx: &Context<'_, Self>) -> DiffKey {
        let Some(pane) = self.diff.diffs.get(workspace) else {
            return DiffKey::Ignored;
        };
        let used = pane.key(key) == KeyOutcome::Consumed;
        let full = self.run_diff_effects(workspace, cx);
        match (full, used) {
            (true, _) => DiffKey::ToggleFull,
            (false, true) => DiffKey::Used,
            (false, false) => DiffKey::Ignored,
        }
    }

    fn run_diff_effects(&mut self, workspace: &str, cx: &Context<'_, Self>) -> bool {
        let Some(pane) = self.diff.diffs.get(workspace) else {
            return false;
        };
        let mut full = false;
        for effect in pane.take_effects() {
            match effect {
                Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Effect::Edit { file, line } => self.diff.edit_request = Some((file, line)),
                Effect::Patch { action, patch } => {
                    self.apply_patch(workspace, action, &patch, cx);
                }
                Effect::Scope(scope) => self.switch_scope(workspace, scope, cx),
                Effect::Turn(at) => {
                    let loader = self
                        .diff
                        .diffs
                        .switch_loader(workspace, Scope::Turn, Some(at));
                    self.start_switch(workspace.to_owned(), loader, Then::default(), cx);
                }
                Effect::Follow => self.set_follow(workspace, cx),
                Effect::FullDiff => full = true,
                Effect::Reload => self.reload_diff(workspace.to_owned(), cx),
                Effect::Layout(mode) => self.keep_layout(mode, cx),
                Effect::Send { text, notes } => self.send_comments(workspace, &text, &notes, cx),
                // only the review diff keeps viewed marks
                Effect::ThreadReply { .. }
                | Effect::ThreadResolve { .. }
                | Effect::PendingSave { .. }
                | Effect::PendingDiscard { .. }
                | Effect::PendingSubmit { .. }
                | Effect::Viewed { .. }
                | Effect::None => {}
            }
        }
        full
    }

    fn send_comments(&mut self, workspace: &str, text: &str, notes: &str, cx: &Context<'_, Self>) {
        self.diff.switch_error = None;
        let pending = match self.diff.diffs.prepare_comments(workspace, text, notes) {
            Ok(pending) => pending,
            Err(message) => return self.comments_sent(workspace, Err(message)),
        };
        let workspace = workspace.to_owned();
        cx.spawn(async move |this, cx| {
            let reply = cx
                .background_executor()
                .spawn(async move { pending.send() })
                .await;
            this.update(cx, |shell, cx| {
                shell.comments_sent(&workspace, reply);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn comments_sent(&mut self, workspace: &str, reply: Result<(), String>) {
        self.diff.diffs.sent(workspace, reply.is_ok());
        if let Err(message) = reply {
            self.diff.switch_error = Some((workspace.to_owned(), message));
        }
    }

    fn switch_scope(&mut self, workspace: &str, scope: Scope, cx: &Context<'_, Self>) {
        let loader = self.diff.diffs.switch_loader(workspace, scope, None);
        self.start_switch(workspace.to_owned(), loader, Then::default(), cx);
    }

    /// Reads off the UI thread and then shows it. A newer switch of the workspace drops this one.
    fn start_switch(&mut self, ws: String, loader: Loader, then: Then, cx: &Context<'_, Self>) {
        let then = Then {
            opening: then
                .opening
                .or_else(|| self.diff.over.switches.get(&ws)?.then.opening),
            ..then
        };
        if let Some(pane) = self.diff.diffs.get(&ws) {
            pane.expect_scope(Some(loader.scope()));
        }
        let (read, name) = (loader.clone(), ws.clone());
        let window = self.window.handle;
        let task = cx.spawn(async move |this, cx| {
            let read = load_task(Some(read), cx).await;
            land(window, &this, (name, read), cx);
        });
        let switch = Switch {
            loader,
            then,
            _task: task,
        };
        self.diff.over.switches.insert(ws, switch);
    }

    fn apply_patch(
        &mut self,
        workspace: &str,
        action: PatchAction,
        patch: &str,
        cx: &Context<'_, Self>,
    ) {
        self.diff.clear_errors();
        let job = match self.diff.diffs.prepare_patch(workspace, action, patch) {
            Ok(job) => job,
            Err(message) => return self.report(format!("{workspace}: {message}")),
        };
        let ws = workspace.to_owned();
        // Detached: dropping the task could cancel the post.
        cx.spawn(async move |this, cx| {
            let patched = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            this.update(cx, |shell, cx| shell.patch_done(ws, patched, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    /// A refusal is reported, so no later read clears it. A read in flight may predate the patch, so it is asked for
    /// again.
    fn patch_done(&mut self, ws: String, patched: Patched, cx: &mut Context<'_, Self>) {
        let left = self.diff.diffs.left_scope(&ws, &patched);
        if let Err(message) = self.diff.diffs.patched(&ws, patched) {
            self.report(format!("{ws}: {message}"));
        }
        let pending = self.drop_switch(&ws);
        let stale = self.diff.column.loading(&ws) || (left && pending.is_none());
        if let Some(switch) = pending {
            self.start_switch(ws.clone(), switch.loader, switch.then, cx);
        }
        if stale {
            self.reload_diff(ws, cx);
        }
        cx.notify();
    }

    /// Drops a pending scope or turn switch. An opening read stays, since only its replacement may end it.
    fn drop_step(&mut self, ws: &str) {
        if !self.opening(ws) {
            self.drop_switch(ws);
        }
    }

    fn opening(&self, ws: &str) -> bool {
        self.diff
            .over
            .switches
            .get(ws)
            .is_some_and(|switch| switch.then.opening.is_some())
    }

    fn drop_switch(&mut self, ws: &str) -> Option<Switch> {
        if let Some(pane) = self.diff.diffs.get(ws) {
            pane.expect_scope(None);
        }
        self.diff.over.switches.remove(ws)
    }

    /// Redraws only on a change.
    fn follow_loaded(
        &mut self,
        workspace: &str,
        loaded: Result<Loaded, String>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.placement(workspace) == Placement::Hidden
            && self.full_diff() != Some(workspace)
            && changes_host::wanted(self).as_deref() != Some(workspace)
        {
            return;
        }
        if self.diff.over.peek.state.open(workspace).is_some()
            && self
                .diff
                .diffs
                .get(workspace)
                .is_some_and(|pane| pane.following())
        {
            return;
        }
        let changed = match loaded {
            Ok(loaded) => {
                let recovered = self
                    .diff
                    .error
                    .take_if(|(failed, _)| failed == workspace)
                    .is_some();
                let cleared = self
                    .diff
                    .switch_error
                    .take_if(|(failed, _)| failed == workspace)
                    .is_some();
                self.diff.diffs.install(workspace, loaded) || cleared || recovered
            }
            Err(message) => {
                self.diff.column.load_failed(workspace);
                self.diff.error = Some((workspace.to_owned(), message));
                true
            }
        };
        if changed {
            cx.notify();
        }
    }

    /// None once the pane is gone or no longer follows.
    fn follow_source(&mut self, workspace: &str) -> Option<Loader> {
        let following = self.diff.diffs.get(workspace)?.following();
        following.then(|| self.diff.diffs.loader(workspace))
    }

    /// As the pane's follow mode says.
    fn set_follow(&mut self, workspace: &str, cx: &Context<'_, Self>) {
        let Some(interval) = self
            .diff
            .diffs
            .get(workspace)
            .filter(|pane| pane.following())
            .map(|pane| pane.follow_interval())
        else {
            self.diff.diffs.unfollow(workspace);
            return;
        };
        let name = workspace.to_owned();
        let task = cx.spawn(async move |this, cx| {
            let mut alive = true;
            while alive {
                cx.background_executor().timer(interval).await;
                let source = this.update(cx, |shell, _| shell.follow_source(&name));
                let source = source.ok().flatten();
                let loaded = load_task(source, cx).await;
                alive = show_loaded(&this, &name, loaded, cx);
            }
        });
        self.diff.diffs.follow(workspace, task);
    }

    const fn open_tab(&self) -> Option<Tab> {
        match self.layers.overlay {
            Overlay::Tab(tab) => Some(tab),
            Overlay::None | Overlay::Review | Overlay::Composer => None,
        }
    }

    /// Starts its session on first use.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.focus_overlay(window, cx);
            return;
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            window.focus(&self.window.focus, cx);
            return;
        };
        if self.diff_alone(&workspace) {
            self.diff.column.focus(&workspace);
            window.focus(&self.window.focus, cx);
            return;
        }
        let Some(id) = self.session_of(&workspace, cx) else {
            window.focus(&self.window.focus, cx);
            return;
        };
        if let Some(handle) = self.panes.terminals.focus_handle(&id, cx) {
            window.focus(&handle, cx);
        }
    }

    /// The tab's terminal takes it only when no overlay, diff or side pane has it.
    fn focus_pane(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_overlay(window, cx);
        if self.layers.overlay == Overlay::None
            && self.diff_workspace().is_none()
            && !self.tops.focused
            && !self.side_list_focused()
        {
            self.focus_tab(window, cx);
        }
    }

    /// Unless it is already the one shown.
    fn sync_top(&mut self, cx: &Context<'_, Self>) {
        self.sync_screen();
        popover_glue::sync(self, cx);
        content_host::follow(self, cx);
        let Some(ws) = self.controller.panel_workspace().map(str::to_owned) else {
            if self.controller.workspaces().focused().is_none() {
                self.tops.shown = None;
                self.tops.parked = None;
            } else if self.tops.shown.is_some() {
                self.focus_top(false);
                self.focus_turns(false);
                popover_glue::feed(self, Input::Dismiss, cx);
                self.tops.parked = self.tops.shown.take();
            }
            self.tops.focused = false;
            return;
        };
        if let Some(parked) = self.tops.parked.take()
            && parked.host.ws() == ws
        {
            self.tops.shown = Some(parked);
        }
        if self
            .tops
            .shown
            .as_ref()
            .is_some_and(|top| top.host.ws() == ws)
        {
            return;
        }
        let link = start_link(Some(&ws), &self.launched.settings);
        let mut host = TopHost::new(&ws, link.as_ref().map(|link| link.commands.clone()));
        host.set_down(self.link.down());
        let listen = link.as_ref().map(|link| listen(link.events.clone(), cx));
        self.tops.shown = Some(TopState {
            host,
            turns: TurnsHost::new(&ws),
            turns_keys: TurnsKeys::Free,
            turns_scroll: UniformListScrollHandle::new(),
            turns_shown: None,
            details_open: false,
            over_details: false,
            indicators: indicators::Watch::default(),
            checks: crate::local_checks::Held::new(&ws),
            log: None,
            link,
            _listen: listen,
        });
        self.focus_top(false);
    }

    fn focus_top(&mut self, focused: bool) {
        self.tops.focused = focused;
        if focused {
            self.focus_turns(false);
            self.diff.column.blur();
        }
        if let Some(top) = self.tops.shown.as_mut() {
            top.host.focus_changed(focused);
        }
    }

    fn release_hidden_top(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.tops.focused && self.top_line_height() == 0.0 {
            self.focus_top(false);
            self.focus_pane(window, cx);
        }
    }

    fn toggle_top(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top_line_height() == 0.0 && !self.tops.focused {
            return;
        }
        // Full draws no top row to take the keyboard
        if view_mode_host::full(self).is_some() {
            view_mode_host::leave(self, window, cx);
        }
        if self.tops.focused {
            self.focus_top(false);
            self.focus_tab(window, cx);
        } else {
            self.focus_top(true);
            window.focus(&self.window.focus, cx);
        }
    }

    fn turns_focused(&self) -> bool {
        self.tops
            .shown
            .as_ref()
            .is_some_and(|top| top.turns_keys == TurnsKeys::Held)
            && split_view::turns_drawn(self)
    }

    /// The turns, the findings table, the requests or the proposals have the keys.
    fn side_list_focused(&self) -> bool {
        self.turns_focused()
            || findings_glue::focused(self)
            || requests_side::focused(self)
            || proposals_side::focused(self)
    }

    /// The requests or the proposals stand in the orchestrator's terminal's place.
    fn root_covered(&self) -> bool {
        requests_side::on_root(self) || proposals_side::on_root(self)
    }

    const fn uncover_root(&mut self) {
        requests_side::leave_root(self);
        proposals_side::leave_root(self);
    }

    fn focus_turns(&mut self, focused: bool) {
        findings_glue::release(self);
        requests_side::release(self);
        proposals_side::release(self);
        if focused {
            self.diff.column.blur();
        }
        if let Some(top) = self.tops.shown.as_mut() {
            top.turns_keys = if focused {
                TurnsKeys::Held
            } else {
                TurnsKeys::Free
            };
        }
    }

    fn sides_with_turns(&self, sides: Sides, ws: &str) -> Sides {
        if split_view::editor_runs(self, ws) {
            sides.with_turns_beside_editor()
        } else {
            sides.with_turns()
        }
    }

    /// Takes the keyboard to the turns, showing them first; from there it closes them.
    fn toggle_turns(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(ws) = self.tops.shown.as_ref().map(|top| top.host.ws().to_owned()) else {
            return;
        };
        self.leave_orchestrator();
        self.uncover();
        self.focus_top(false);
        if self.turns_focused() {
            self.close_turns(window, cx);
        } else {
            self.layers.overlay = Overlay::None;
            if let Some(sides) = split_view::split_sides(self) {
                split_view::set_sides(self, self.sides_with_turns(sides, &ws), cx);
                self.reveal_content(Content::Turns);
            } else {
                self.diff.column.close_full(&ws);
            }
            self.focus_turns(true);
            window.focus(&self.window.focus, cx);
        }
        cx.notify();
    }

    fn turns_shown(&self) -> bool {
        !self.layers.overlay.covers() && split_view::turns_drawn(self)
    }

    /// The header's button, which closes the turns it shows whether or not they have the keyboard.
    fn press_turns(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.turns_shown() {
            self.close_turns(window, cx);
            cx.notify();
        } else {
            self.focus_turns(false);
            self.toggle_turns(window, cx);
        }
    }

    fn close_turns(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_turns(false);
        if let Some(sides) = split_view::split_sides(self) {
            split_view::set_sides(self, sides.without_turns(), cx);
        }
        self.focus_pane(window, cx);
    }

    /// The diff takes the side beside the turns, so asking for one never hides them.
    fn room_for_turn_diff(&mut self, cx: &Context<'_, Self>) {
        let Some(sides) = split_view::split_sides(self) else {
            return;
        };
        split_view::set_sides(self, sides.diff_beside_turns(), cx);
        self.reveal_content(Content::Diff);
    }

    fn reveal_content(&mut self, content: Content) {
        if let Some(side) = self.diff.column.sides.side_of(content) {
            self.diff.column.reveal(side);
        }
    }

    fn click_turns(&mut self, line: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(top) = self.tops.shown.as_mut() else {
            return;
        };
        if let Some(intent) = top.turns.click(line) {
            self.run_turns_intent(intent, window, cx);
        }
        cx.notify();
    }

    /// A file the panel opened shows its workspace's diff.
    fn route_to_turns(
        &mut self,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if !self.turns_focused() {
            return false;
        }
        let Some(top) = self.tops.shown.as_mut() else {
            return false;
        };
        let (outcome, intent) = top.turns.key(key);
        if let Some(intent) = intent {
            self.run_turns_intent(intent, window, cx);
        }

        outcome == KeyOutcome::Consumed
    }

    fn run_turns_intent(
        &mut self,
        intent: TurnsIntent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match intent {
            TurnsIntent::Diff(target) => {
                let file = (target.repo.as_str(), target.path.as_str());
                self.focus_turns(false);
                self.room_for_turn_diff(cx);
                self.show_turn_diff(&target.ws, target.turn_at, Some(file), cx);
                window.focus(&self.window.focus, cx);
            }
            TurnsIntent::Turn { ws, turn_at } => {
                self.focus_turns(false);
                self.room_for_turn_diff(cx);
                self.show_turn_diff(&ws, turn_at, None, cx);
                window.focus(&self.window.focus, cx);
            }
            TurnsIntent::Follow { ws, turn_at, file } => {
                let file = file
                    .as_ref()
                    .map(|(repo, path)| (repo.as_str(), path.as_str()));
                self.follow_turn_diff(&ws, turn_at, file, cx);
                cx.notify();
            }
            TurnsIntent::Edit(target) => {
                let file = (target.repo.as_str(), target.path.as_str());
                self.follow_turn_diff(&target.ws, target.turn_at, Some(file), cx);
                self.focus_turns(false);
                let path = Path::new(&target.repo).join(&target.path);
                if self.panes.terminals.has_file(&target.ws, &path) {
                    self.edit_path(&target.ws, (&path, None), window, cx);
                } else {
                    self.report(format!("{} no longer exists", path.display()));
                    cx.notify();
                }
            }
            TurnsIntent::ToggleEverything => {
                if let Some(ws) = self.diff_on_screen() {
                    let everything = self
                        .diff
                        .diffs
                        .get(&ws)
                        .is_some_and(|pane| pane.state().everything());
                    self.show_everything(&ws, !everything, window, cx);
                }
            }
            TurnsIntent::ToggleContext => {
                if let Some(ws) = self.diff_on_screen() {
                    self.change_diff(&ws, window, cx, DiffPane::toggle_relaxed);
                }
            }
            TurnsIntent::Close => self.close_turns(window, cx),
        }
    }

    /// Repoints a diff already on screen; a hidden one stays hidden. The read runs
    /// off the UI thread, and a newer move drops it.
    fn follow_turn_diff(
        &mut self,
        ws: &str,
        turn_at: u64,
        file: Option<(&str, &str)>,
        cx: &Context<'_, Self>,
    ) {
        self.drop_step(ws);
        if self.diff_on_screen().as_deref() != Some(ws) {
            return;
        }
        self.diff.diffs.ensure(ws);
        let Some(loader) = self.diff.diffs.turn_loader(ws, turn_at) else {
            if let Some(file) = file
                && let Err(message) = self.diff.diffs.goto(ws, file)
            {
                self.diff.switch_error = Some((ws.to_owned(), message));
            }
            return;
        };
        let file = file.map(|(repo, path)| (repo.to_owned(), path.to_owned()));
        let then = Then {
            file,
            ..Then::default()
        };
        self.start_switch(ws.to_owned(), loader, then, cx);
    }

    fn switched(
        &mut self,
        ws: String,
        read: Option<Result<Loaded, String>>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let then = self
            .drop_switch(&ws)
            .map_or_else(Then::default, |switch| switch.then);
        let opening = then.opening;
        let Some(read) = read.filter(|_| self.diff.diffs.has(&ws)) else {
            return;
        };
        let file = then
            .file
            .as_ref()
            .map(|(repo, path)| (repo.as_str(), path.as_str()));
        let shown = read.and_then(|loaded| {
            self.diff
                .diffs
                .show_read(&ws, loaded, file, opening.is_some())
        });
        if let Some(code) = then.code.as_ref().filter(|_| shown.is_ok())
            && !self.diff.diffs.show_code(&ws, code)
            && then.or_edit
            && self.controller.workspaces().focused() == Some(ws.as_str())
        {
            self.edit_code(&ws, code, window, cx);
        }
        match (shown, opening) {
            (Ok(()), _) => drop(self.diff.switch_error.take_if(|(failed, _)| *failed == ws)),
            (Err(message), Some(from)) => self.open_failed(from, (ws, message), window, cx),
            (Err(message), None) => self.diff.switch_error = Some((ws, message)),
        }
        cx.notify();
    }

    /// Only when the focused tab is that workspace's.
    fn show_turn_diff(
        &mut self,
        ws: &str,
        turn_at: u64,
        file: Option<(&str, &str)>,
        cx: &Context<'_, Self>,
    ) {
        if self.raise_diff(ws, cx) {
            let loader = self
                .diff
                .diffs
                .switch_loader(ws, Scope::Turn, Some(turn_at));
            let file = file.map(|(repo, path)| (repo.to_owned(), path.to_owned()));
            let then = Then {
                file,
                ..Then::default()
            };
            self.start_switch(ws.to_owned(), loader, then, cx);
        }
    }

    /// Puts the diff of `ws` on screen with the keyboard; false when its tab is not the focused one.
    fn raise_diff(&mut self, ws: &str, cx: &Context<'_, Self>) -> bool {
        self.drop_step(ws);
        if self.controller.workspaces().focused() == Some(ws) {
            pending_side::dismiss(self);
            output_side::close(self);
        }
        if self.diff_on_screen().is_none() {
            let beside = split_view::split_sides(self);
            match self.controller.workspaces().focused().map(str::to_owned) {
                Some(focused) if beside.is_some_and(|sides| !sides.shows(Content::Diff)) => {
                    self.cover_with_diff(focused, cx);
                }
                Some(_) | None => self.flip_diff(cx),
            }
        }
        let shown = self.diff_on_screen().as_deref() == Some(ws);
        if shown {
            self.diff.column.focus(ws);
            self.diff.diffs.ensure(ws);
        }
        shown
    }

    /// What a list panel calls to show the code a row is about, in the diff of `ws` or between two of its commits.
    pub(crate) fn show_code(
        &mut self,
        ws: &str,
        code: CodeRef,
        commits: Option<CommitRange>,
        cx: &Context<'_, Self>,
    ) {
        if self.raise_diff(ws, cx) {
            let loader = self.diff.diffs.code_loader(ws, commits);
            let then = Then {
                code: Some(code),
                ..Then::default()
            };
            self.start_switch(ws.to_owned(), loader, then, cx);
        }
    }

    /// Shows the code in the diff of `ws`, and opens its file when the diff does not hold it.
    fn show_code_or_edit(
        &mut self,
        ws: &str,
        code: CodeRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.go_to(ws, window, cx);
        if self.raise_diff(ws, cx) {
            let loader = self.diff.diffs.code_loader(ws, None);
            let then = Then {
                code: Some(code),
                or_edit: true,
                ..Then::default()
            };
            self.start_switch(ws.to_owned(), loader, then, cx);
        } else {
            self.edit_code(ws, &code, window, cx);
        }
    }

    fn edit_code(
        &mut self,
        ws: &str,
        code: &CodeRef,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let file = self
            .launched
            .root
            .join(ws)
            .join(&code.repo)
            .join(&code.path);
        let line = code
            .lines
            .as_ref()
            .and_then(|lines| u32::try_from(*lines.start()).ok());
        if self.diff.over.back.contains_key(ws) {
            self.reports.notice = Some("Close the open editor first".to_owned());
            return;
        }
        self.edit_over_diff(ws.to_owned(), (&file, line), window, cx);
    }

    fn toggle_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<'_, Self>) {
        let target = Overlay::Tab(tab);
        if self.layers.overlay == target {
            self.layers.overlay = Overlay::None;
            self.focus_tab(window, cx);
            return;
        }
        self.layers.overlay = target;
        if tab.lists_prs() {
            self.tabs.prs_mut().show_yours(tab == Tab::Mine);
        }
        self.repos.picked = None;
        self.running.model.opened();
        window.focus(&self.window.focus, cx);
        if tab == Tab::Orchestrator {
            self.thread.show_terminal(false);
            self.uncover_root();
            self.controller.release();
            self.panes
                .terminals
                .ensure_orchestrator(self.reach.daemon.as_ref(), cx);
            self.focus_overlay(window, cx);
        } else {
            if tab == Tab::Changelog {
                changelog_host::open(self);
            }
            if tab == Tab::Welcome {
                welcome_host::opened(self);
            }
            self.read_tab(tab, cx);
        }
    }

    fn focus_overlay(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.layers.overlay == Overlay::Tab(Tab::Orchestrator)
            && !self.thread_shown()
            && !self.root_covered()
            && let Some(handle) = self
                .panes
                .terminals
                .focus_handle(&Terminals::orchestrator_id(), cx)
        {
            window.focus(&handle, cx);
        } else {
            window.focus(&self.window.focus, cx);
        }
    }

    const fn thread_shown(&self) -> bool {
        self.chat.enabled && self.thread.shown()
    }

    fn root_prompted(&self) -> bool {
        self.layers.overlay == Overlay::Tab(Tab::Orchestrator)
            && self.thread_shown()
            && !self.root_covered()
    }

    fn root_composer(&mut self) -> &mut ComposerHost {
        self.composers.open(ORCHESTRATOR, || {
            ComposerHost::new(
                &self.chat,
                ORCHESTRATOR,
                self.launched.root.clone(),
                self.reach.daemon.clone(),
            )
        })
    }

    fn root_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let enter = key.name == "enter";
        if key.modifiers.contains(Modifiers::ALT) && !enter {
            return false;
        }
        if self.layers.cover != Cover::None {
            return true;
        }
        if enter && key.modifiers == Modifiers::NONE && self.root_composer().is_blank() {
            self.switch_thread(true, window, cx);
            return true;
        }
        self.root_composer();

        self.host_key(ORCHESTRATOR, key, text, cx)
    }

    /// Changes the thread of `ws`'s SDK view, or `@root`'s, and redraws.
    pub(crate) fn in_thread(&mut self, ws: Option<&str>, press: Press, cx: &mut Context<'_, Self>) {
        let thread = match ws {
            Some(ws) => self.sdk.thread_mut(ws),
            None => Some(&mut self.thread),
        };
        if let Some(thread) = thread {
            thread.press(press);
            cx.notify();
        }
    }

    fn thread_read(&mut self, body: Result<String, FetchError>) -> bool {
        let had = self.thread.has_thread();
        let changed = self.thread.apply(body.map_err(|error| error.to_string()));
        if !had && self.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.thread.show_terminal(true);
        }

        self.chat.enabled && changed
    }

    fn switch_thread(&mut self, terminal: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.thread.show_terminal(terminal);
        self.uncover_root();
        self.focus_overlay(window, cx);
        cx.notify();
    }

    fn thread_key(
        &mut self,
        key: &Key,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.layers.cover == Cover::None
            && !keystroke.modifiers.modified()
            && self.layers.overlay == Overlay::None
            && !self.turns_focused()
            && sdk_view::ask_key(self, key, cx)
        {
            return true;
        }
        if !self.root_prompted()
            || self.layers.cover != Cover::None
            || keystroke.modifiers.modified()
            || !self.root_composer().is_blank()
        {
            return false;
        }

        key.name
            .parse()
            .is_ok_and(|number| self.answer_question(number, window, cx))
    }

    pub(crate) fn answer_question(
        &mut self,
        number: usize,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let id = Terminals::orchestrator_id();
        let terminals = &self.panes.terminals;
        match self
            .thread
            .choose(number, |keys| terminals.type_into(&id, keys))
        {
            Answering::Ignored => return false,
            Answering::Failed => self.report(NO_ORCHESTRATOR),
            Answering::Answered => self.reports.notice = None,
            Answering::Typing => {
                self.reports.notice = None;
                self.switch_thread(true, window, cx);
            }
        }
        cx.notify();

        true
    }

    fn leave_orchestrator(&mut self) {
        if self.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.layers.overlay = Overlay::None;
        }
    }

    fn read_tab(&self, tab: Tab, cx: &Context<'_, Self>) {
        for view in self.tabs.views(tab) {
            self.read_view(view, cx);
        }
    }

    fn read_view(&self, view: ViewKey, cx: &Context<'_, Self>) {
        if !self.tabs.gates.begin(&view) {
            return;
        }
        let reader = Reader::new(view, self.reach.daemon.clone());
        cx.spawn(async move |this, cx| {
            let (key, body) = cx
                .background_executor()
                .spawn(async move { reader.run() })
                .await;
            this.update(cx, |shell, cx| {
                screensaver_host::on_read(shell, &key, body.as_deref().ok(), cx);
                sdk_view::read(shell, &key, body.as_deref(), cx);
                shell.tab_read(&key, body, cx);
                shell.finish_read(&key, cx);
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn finish_read(&self, key: &ViewKey, cx: &Context<'_, Self>) {
        let peeked = header_host::peeked_view(self).as_ref() == Some(key);
        let wanted = artifacts_host::wants(self, key)
            || findings_glue::wants(self, key)
            || feedback_host::wants(self, key)
            || self.tabs.wants(key, self.open_tab())
            || sdk_view::wants(self, key);
        let showing = screensaver_host::wants(self, key);
        if self.tabs.gates.finish(key) && (peeked || wanted || showing) {
            self.read_view(key.clone(), cx);
        }
    }

    fn count_running(&mut self, body: &Result<String, FetchError>) -> bool {
        let running = body
            .as_ref()
            .ok()
            .and_then(|text| status_bar::running_apps(text));

        std::mem::replace(&mut self.link.apps, running) != running
    }

    fn apps_read(
        &mut self,
        key: &ViewKey,
        body: &Result<String, FetchError>,
        cx: &Context<'_, Self>,
    ) -> bool {
        let counted = *key == ViewKey::Apps && self.count_running(body);
        let listed = *key == ViewKey::Apps && self.running.model.apply(body);
        if listed {
            self.running.follow();
        }
        let used = *key == ViewKey::AppsUsage && self.running.model.apply_usage(body);
        let changed = self.header.apps.apply(key, body);
        let focused = self.controller.workspaces().focused();
        let usage = self.menus.popover.open() == Some(&Hung::Usage);
        let headed = *key == ViewKey::Procs
            && match body {
                Ok(text) => self.heading.apply(text, focused, usage),
                Err(_) => self.heading.forget(focused, usage),
            };
        let open = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|ws| self.header.apps.is_open(ws));
        if changed && open && *key == ViewKey::Apps {
            self.read_view(ViewKey::Procs, cx);
        }

        changed || counted || headed || listed || used
    }

    fn running_area(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let on_intent: running_view::OnIntent = Rc::new(move |intent, window, cx| {
            shell
                .update(cx, |shell, cx| {
                    shell.run_running(intent, window, cx);
                    cx.notify();
                })
                .unwrap_or_default();
        });
        let down = self.reach.down();

        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            self.launched.section.list_width,
            self.controller.column_shown(),
        );
        let place = running_panel(f32::from(viewport.width), sizes.sidebar);

        let header = running_view::header(&self.running, down, &self.launched.theme, &on_intent);
        let screen =
            running_view::screen(&self.running, down, place, &self.launched.theme, &on_intent);
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(header_row::draw(self, "running", header, 0.0, cx))
            .child(screen)
            .into_any_element()
    }

    fn run_running(
        &mut self,
        intent: running::Intent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match intent {
            running::Intent::Open(url) => cx.open_url(&url),
            running::Intent::Toggle(row) => {
                self.running.model.pressed(&row);
                header_host::press_app(self, &row, cx);
            }
            running::Intent::Restart(row) => {
                self.running.model.pressed(&row);
                let call = row.restart_call();
                header_host::send_app(self, call, Some(("Restart", *row)), cx);
            }
            running::Intent::Select(row) => {
                self.running.model.pressed(&row);
            }
            running::Intent::Log(path) => cx.open_with_system(&path),
            running::Intent::GoTo(Destination::Workspace(ws)) => self.go_to(&ws, window, cx),
            running::Intent::GoTo(Destination::Repo(repo)) => self.go_to_repo(repo, window, cx),
            running::Intent::Filter(chip) => {
                self.running.model.filter(chip);
                self.running.follow();
            }
            running::Intent::Sort(column) => {
                self.running.model.sort_by(column);
                self.running.follow();
            }
            running::Intent::AskStop => self.running.model.ask(),
            running::Intent::Cancel => self.running.model.cancel(),
            running::Intent::Confirm => {
                for row in self.running.model.confirmed() {
                    header_host::press_app(self, &row, cx);
                }
            }
        }
        cx.notify();
        self.tail_log(cx);
    }

    fn tab_read(
        &mut self,
        key: &ViewKey,
        body: Result<String, FetchError>,
        cx: &mut Context<'_, Self>,
    ) {
        content_host::apply(self, key, &body, cx);
        if (self.tops.shown.as_mut()).is_some_and(|top| top.indicators.read(key, &body)) {
            if let Err(why) = &body {
                self.report(why.to_string());
            }
            cx.notify();
        }
        if *key == ViewKey::Prs(PrKind::Reviews) {
            self.reviews.diff.stale();
            self.tabs.held().stale();
            findings_glue::stale(self);
        }
        // the server names one key for every scope's list
        let chosen = self.tabs.work().view_key();
        if *key == ViewKey::Worklist && chosen != ViewKey::Worklist {
            self.read_view(chosen, cx);
        }
        let suggested = match (key, &body) {
            (ViewKey::Worklist, Ok(text)) => self.controller.apply_worklist(text),
            _ => false,
        };
        let heads = match (key, &body) {
            (ViewKey::Armadas, Ok(text)) => self.controller.apply_armadas(text),
            _ => false,
        };
        let repos = self.repos_read(key, &body);
        let apps = self.apps_read(key, &body, cx);
        let artifacts = artifacts_host::read(self, key, &body, cx);
        let findings = findings_glue::read(self, key, &body);
        if *key == ViewKey::Apps {
            self.tail_log(cx);
        }
        let changed = self.tabs.apply(key, body)
            && (*key != ViewKey::Procs || self.open_tab() == Some(Tab::Perf));
        changelog_host::read(self, key);
        finished_diff_host::read(self, key, cx);
        if changed || suggested || apps || heads || repos || artifacts || findings {
            cx.notify();
        }
    }

    /// Fetches what the picked finished workspace has not read yet.
    fn read_picked_unread(&self, cx: &Context<'_, Self>) {
        if self.open_tab() == Some(Tab::Finished) {
            for view in self.tabs.finished_shown().unread() {
                self.read_view(view, cx);
            }
        }
    }

    fn pick_finished(&mut self, ws: &str, cx: &mut Context<'_, Self>) {
        if self.tabs.finished_pane().select(ws) {
            self.read_picked_unread(cx);
            cx.notify();
        }
    }

    fn act_audit(&mut self, act: audit_view::Act, window: &mut Window, cx: &mut Context<'_, Self>) {
        use audit_view::Act;

        let pane = self.tabs.audit_pane();
        let refiltered = match act {
            Act::Window(picked) => pane.set_window(picked),
            Act::Outcome(outcome) => pane.set_outcome(outcome),
            Act::Workspace(ws) => pane.set_workspace(ws.as_deref()),
            Act::Action(action) => pane.set_action(action.as_deref()),
            Act::Clear => pane.clear_filters(),
            Act::Older => {
                if let Some(view) = pane.load_older() {
                    self.read_view(view, cx);
                }
                false
            }
            Act::Follow(goto) => {
                self.follow(goto, window, cx);
                false
            }
        };
        if refiltered {
            self.read_tab(Tab::Audit, cx);
            cx.notify();
        }
    }

    fn audit_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let on_act: audit_view::OnAct = Rc::new(move |act, window, cx| {
            shell
                .update(cx, |shell, cx| shell.act_audit(act, window, cx))
                .unwrap_or_default();
        });

        let pane = self.tabs.audit_shown();
        let header = ViewHeader {
            controls: audit_view::controls(pane, &self.launched.theme, &on_act),
            ..ViewHeader::default()
        };
        audit_view::screen(
            pane,
            &self.scrolls.panes.audit,
            &self.launched.theme,
            header_row::draw(self, "audit", header, 0.0, cx),
            &on_act,
        )
        .into_any_element()
    }

    fn finished_area(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        if let Some(whole) = finished_diff_host::area(self, cx) {
            return whole;
        }
        finished_diff_host::sync(self);
        let shell = cx.entity().downgrade();
        let on_select: finished_view::OnSelect = Rc::new(move |ws, _, cx| {
            shell
                .update(cx, |shell, cx| shell.pick_finished(ws, cx))
                .unwrap_or_default();
        });

        let shell = cx.entity().downgrade();
        let on_fold: finished_view::OnFold = Rc::new(move |section, _, cx| {
            shell
                .update(cx, |shell, cx| {
                    finished_glue::fold(shell, section, cx);
                })
                .unwrap_or_default();
        });

        let shell = cx.entity().downgrade();
        let on_restart: finished_view::OnRestart = Rc::new(move |ws, at, window, cx| {
            shell
                .update(cx, |shell, cx| {
                    finished_glue::restart(shell, ws, at, window, cx);
                })
                .unwrap_or_default();
        });

        let shell = cx.entity().downgrade();
        let on_repo: finished_release::OnRepo = Rc::new(move |repo, window, cx| {
            shell
                .update(cx, |shell, cx| {
                    shell.go_to_repo(repo.to_owned(), window, cx);
                })
                .unwrap_or_default();
        });

        let shell = cx.entity().downgrade();
        let back = IconButton::new(
            "finished-back",
            Lucide::ArrowLeft,
            "Back to the fleet",
            &self.launched.theme,
        )
        .on_press(FINISHED_BACK, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.show(Screen::Fleet, window, cx));
        });

        let shell = cx.entity().downgrade();
        let on_turn: finished_view::OnTurn = Rc::new(move |act, _, cx| {
            shell
                .update(cx, |shell, cx| finished_glue::turn(shell, act, cx))
                .unwrap_or_default();
        });

        let shell = cx.entity().downgrade();
        let on_whole: finished_view::OnWhole = Rc::new(move |_, cx| {
            shell
                .update(cx, finished_diff_host::open)
                .unwrap_or_default();
        });

        finished_view::screen(
            finished_view::Shown {
                pane: self.tabs.finished_shown(),
                listed: self.finished.whole.listed.as_ref(),
            },
            finished_view::Header {
                back,
                find: &self.finished.field,
            },
            &self.scrolls.panes.finished,
            &self.launched.theme,
            &finished_view::Handlers {
                whole: on_whole,
                select: on_select,
                fold: on_fold,
                restart: on_restart,
                repo: on_repo,
                turn: on_turn,
            },
        )
        .into_any_element()
    }

    /// Going to the screen already shown keeps it, unlike an Alt chord.
    fn show_screen(
        &mut self,
        screen: &screens::Row,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.layers.cover = Cover::None;
        self.diff.over.full = None;
        self.controller.turn_to(screen.screen);
        if screen.screen == Screen::Fleet {
            self.pick_fleet(None);
        }
        match screen.tab {
            Some(tab) if self.open_tab() != Some(tab) => self.toggle_tab(tab, window, cx),
            Some(tab) => {
                if tab == Tab::Orchestrator {
                    self.panes
                        .terminals
                        .ensure_orchestrator(self.reach.daemon.as_ref(), cx);
                }
                self.focus_overlay(window, cx);
            }
            None => {
                self.layers.overlay = Overlay::None;
                self.focus_pane(window, cx);
            }
        }
        cx.notify();
    }

    /// Returns whether to redraw.
    fn repos_read(&mut self, key: &ViewKey, body: &Result<String, FetchError>) -> bool {
        let applied = if let ViewKey::Checkout(repo) = key {
            self.repos.apply_checkout(repo, body)
        } else if *key == ViewKey::Repos {
            self.repos.apply(body)
        } else {
            return false;
        };
        applied.unwrap_or_else(|why| {
            self.report(why);
            false
        })
    }

    /// Reads a tab again only while it is open. Returns false: the read itself redraws.
    fn reread_open(&self, tab: Tab, cx: &Context<'_, Self>) -> bool {
        if self.open_tab() == Some(tab) {
            self.read_tab(tab, cx);
        }
        false
    }

    fn go_to_repo(&mut self, repo: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(row) = SCREENS.iter().find(|row| row.screen == Screen::Repos) else {
            return;
        };
        self.show_screen(row, window, cx);
        repos_host::pick(self, Some(repo), cx);
    }

    fn pick_screen(&mut self, index: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(screen) = SCREENS.get(index) {
            self.show_screen(screen, window, cx);
        }
    }

    fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.layers.cover == Cover::Shortcuts {
            self.layers.cover = Cover::None;
            if !self.layers.shortcuts_by_key {
                self.focus_pane(window, cx);
            }
        } else {
            self.show_shortcuts();
            self.layers.shortcuts_by_key = false;
            window.focus(&self.window.focus, cx);
        }
        cx.notify();
    }

    fn show_shortcuts(&mut self) {
        self.layers.cover = Cover::Shortcuts;
        self.layers
            .shortcuts_scroll
            .set_offset(gpui::Point::default());
    }

    fn comment_workspace(&self) -> Option<String> {
        let uncovered = self.layers.overlay == Overlay::None
            && self.layers.cover == Cover::None
            && !self.tops.focused
            && !self.side_list_focused();
        let open = self.full_diff().is_some() || uncovered;
        self.diff_workspace()
            .filter(|workspace| open && self.diff.diffs.writing(workspace))
    }

    fn writing_reply(&self) -> bool {
        self.open_tab() == Some(Tab::Prs)
            && self.layers.cover == Cover::None
            && self.reviews.diff.writing()
    }

    fn writing_question(&self) -> bool {
        self.open_tab() == Some(Tab::Prs) && self.layers.cover == Cover::None && self.tabs.asking()
    }

    fn write_question(&mut self, key: &Key, text: Option<&str>, cx: &Context<'_, Self>) -> bool {
        let chord =
            key.modifiers.contains(Modifiers::ALT) || key.modifiers.contains(Modifiers::CTRL);
        if chord || !self.writing_question() {
            return false;
        }
        self.tabs.held().write(&key.name, text);
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }

        true
    }

    fn write_comment(&mut self, key: &Key, text: Option<&str>) -> bool {
        let chord =
            key.modifiers.contains(Modifiers::ALT) || key.modifiers.contains(Modifiers::CTRL);
        if !chord && self.writing_reply() {
            self.reviews.diff.write(&key.name, text);
            return true;
        }
        let Some(workspace) = self.comment_workspace().filter(|_| !chord) else {
            return false;
        };
        if let Some(pane) = self.diff.diffs.get(&workspace) {
            pane.write(&key.name, text);
        }
        true
    }

    /// True when a text field has the keyboard, so `?` is typed into it.
    fn typing(&self) -> bool {
        let popup = matches!(self.layers.overlay, Overlay::Tab(tab) if self.tabs.prompting(tab));
        let open: Vec<_> = [
            (popup, Field::Popup),
            (self.reviews.pane.noting(), Field::Note),
            (
                self.proposals.writing() && proposals_side::focused(self),
                Field::Change,
            ),
            (
                self.requests.writing() && requests_side::focused(self),
                Field::Denial,
            ),
            (
                self.comment_workspace().is_some()
                    || self.writing_reply()
                    || self.writing_question(),
                Field::Comment,
            ),
        ]
        .into_iter()
        .filter_map(|(is_open, field)| is_open.then_some(field))
        .collect();

        self.root_prompted() || is_typing(self.layers.overlay, &open)
    }

    fn place(&self) -> Place {
        if self.full_diff().is_some() {
            return Place::Diff;
        }
        match self.layers.overlay {
            Overlay::Composer => Place::Composer,
            Overlay::Review if self.reviews.pane.reading() => Place::Chunks,
            Overlay::Review => Place::LocalReview,
            _ if requests_side::focused(self) => Place::Requests,
            _ if proposals_side::focused(self) => Place::Proposals,
            Overlay::Tab(tab) => tab_place(tab),
            Overlay::None => self.bare_place(),
        }
    }

    /// Where a key lands with no screen over the pane.
    fn bare_place(&self) -> Place {
        match () {
            () if self.turns_focused() => Place::Turns,
            () if findings_glue::focused(self) => Place::Findings,
            () if self.tops.focused => Place::Top,
            () if self.diff_workspace().is_some() => Place::Diff,
            () if artifacts_host::comments_view::live(self).is_some() => Place::Artifacts,
            () if browser_host::comments_view::live(self).is_some() => Place::Browser,
            () => Place::List,
        }
    }

    /// Escape or `?` closes the sheet, a move key scrolls it, a screen key or chord closes it and goes on to act, and any other key
    /// is dropped.
    fn on_shortcuts(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.layers.cover != Cover::Shortcuts {
            return false;
        }
        if screens::of_key(&event.keystroke).is_some()
            || CHORDS.iter().any(|chord| (chord.matches)(event))
            || chords_host::binds(self, &event.keystroke)
        {
            self.layers.cover = Cover::None;
            return false;
        }
        let step = match event.keystroke.key.as_str() {
            "j" | "down" => -SHEET_STEP,
            "k" | "up" => SHEET_STEP,
            _ => 0.0,
        };
        if step != 0.0 {
            let mut offset = self.layers.shortcuts_scroll.offset();
            let deepest = -f32::from(self.layers.shortcuts_scroll.max_offset().y);
            offset.y = px((f32::from(offset.y) + step).clamp(deepest, 0.0));
            self.layers.shortcuts_scroll.set_offset(offset);
        } else if event.keystroke.key == "escape" || is_help(&event.keystroke) {
            self.toggle_shortcuts(window, cx);
        }
        true
    }

    fn active_screen(&self) -> usize {
        let review = self.controller.workspaces().is_review_focused();

        screens::active(self.open_tab(), review)
    }

    /// What the screen's tab counts; none for one that lists nothing.
    fn screen_total(&self, screen: Screen) -> usize {
        match screen {
            Screen::Fleet => self
                .controller
                .workspaces()
                .cards()
                .iter()
                .filter(|card| !card.review)
                .count(),
            Screen::Reviews => self
                .tabs
                .prs()
                .asked_count()
                .saturating_add(review_sidebar::unlisted(self).len()),
            Screen::Work => self.tabs.work_total(),
            Screen::Running => self.running.model.count().unwrap_or_default(),
            Screen::Checks => self.tabs.check_total(),
            Screen::Armada => self.tabs.armada_shown().needs_you(),
            Screen::Orchestrator
            | Screen::Prs
            | Screen::Repos
            | Screen::Perf
            | Screen::Finished
            | Screen::Audit => 0,
        }
    }

    fn title_bar(&self, cx: &Context<'_, Self>) -> TitleBar {
        let items = SCREENS
            .iter()
            .map(|row| {
                let item = TabItem::new(row.label).control(row.screen.control());
                match u32::try_from(self.screen_total(row.screen)).unwrap_or(u32::MAX) {
                    0 => item,
                    total => item.badge(total),
                }
            })
            .collect();
        let select = cx.entity().downgrade();
        let help = select.clone();
        let screensaver = select.clone();
        let trailing = div()
            .flex()
            .flex_none()
            .self_stretch()
            .items_center()
            .gap(px(f32::from(space::S4)))
            .child(self.milestones_button(cx))
            .child(self.needed_button(cx));

        let settings = select.clone();
        // the gear is the lit one, so no screen's tab is
        let active = if settings_host::open(self) {
            usize::MAX
        } else {
            self.active_screen()
        };

        TitleBar::new(items, active, &self.launched.theme)
            .settings_open(settings_host::open(self))
            .on_settings(move |_, window, cx| {
                let _gone =
                    settings.update(cx, |shell, cx| settings_host::toggle(shell, window, cx));
            })
            .trailing(trailing)
            .on_screen(move |index, window, cx| {
                let _gone = select.update(cx, |shell, cx| shell.pick_screen(index, window, cx));
            })
            .on_screensaver(move |_, window, cx| {
                let _gone =
                    screensaver.update(cx, |shell, cx| screensaver_host::open(shell, window, cx));
            })
            .on_help(move |_, window, cx| {
                let _gone = help.update(cx, |shell, cx| shell.toggle_shortcuts(window, cx));
            })
    }

    fn shortcuts_layer(&self, cx: &Context<'_, Self>) -> Option<Shortcuts> {
        (self.layers.cover == Cover::Shortcuts).then(|| {
            let shell = cx.entity().downgrade();
            Shortcuts::new(
                &self.launched.theme,
                self.place(),
                self.controller.leader_name(),
                &self.layers.shortcuts_scroll,
            )
            .configured(crate::key_groups::configured(
                &self.tabs.bound_keys(),
                &self.tabs.pr_bound_keys(),
                &self.tabs.window_keys(),
                self.tabs.bindings_fault().as_deref(),
            ))
            .hiding(header_host::apps_refusal(self).map(|_| pr_header::HeaderAction::Apps.id()))
            .on_close(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.toggle_shortcuts(window, cx));
            })
        })
    }

    fn toggle_overlay(
        &mut self,
        overlay: Overlay,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.focus_turns(false);
        match overlay {
            Overlay::Composer => self.toggle_composer(window, cx),
            Overlay::Review => reviews_host::toggle_review(self, window, cx),
            Overlay::Tab(tab) => self.toggle_tab(tab, window, cx),
            Overlay::None => {}
        }
    }

    /// Nothing while the chat is off.
    fn toggle_composer(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !self.chat.enabled {
            return;
        }
        self.layers.overlay = if self.layers.overlay == Overlay::Composer {
            Overlay::None
        } else {
            Overlay::Composer
        };
        if self.layers.overlay == Overlay::Composer {
            self.composers.open(&ws, || {
                ComposerHost::new(
                    &self.chat,
                    &ws,
                    self.launched.root.clone(),
                    self.reach.daemon.clone(),
                )
            });
            window.focus(&self.window.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn run_send(ws: String, send: Send, cx: &Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            let note = cx
                .background_executor()
                .spawn(async move { send.run() })
                .await;
            this.update(cx, |shell, cx| {
                shell.finish_send(&ws, note.as_deref());
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn finish_send(&mut self, ws: &str, note: Option<&str>) {
        if let Some(host) = self.composers.get_mut(ws) {
            host.finish(note);
        }
    }

    /// True when it used it.
    fn composer_key(&mut self, key: &Key, text: Option<&str>, cx: &Context<'_, Self>) -> bool {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return false;
        };
        self.host_key(&ws, key, text, cx)
    }

    fn host_key(
        &mut self,
        ws: &str,
        key: &Key,
        text: Option<&str>,
        cx: &Context<'_, Self>,
    ) -> bool {
        let Some(host) = self.composers.get_mut(ws) else {
            return false;
        };
        let (outcome, sends) = host.key(key, text);
        for send in sends {
            Self::run_send(ws.to_owned(), send, cx);
        }

        outcome == KeyOutcome::Consumed
    }

    fn run_job(job: Job, cx: &Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            this.update(cx, |shell, cx| {
                shell.requests.finish(done);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn pause_armada(&self, name: &str, pause: bool, cx: &Context<'_, Self>) {
        self.post_reply(Reply::Armada, armada_pause_call(name, pause), cx);
    }

    fn post_tab_call(&self, tab: Tab, call: ActionCall, cx: &Context<'_, Self>) {
        self.post_reply(Reply::of(tab, &call), call, cx);
    }

    fn post_reply(&self, reply: Reply, call: ActionCall, cx: &Context<'_, Self>) {
        let actions = Arc::clone(&self.reach.tab_actions);
        let saved_levels = call.action == Action::LevelMapping;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { actions::run_off_thread(&actions, &call) })
                .await;
            this.update(cx, |shell, cx| {
                work_host::reread_mapped(shell, saved_levels && result.is_ok(), cx);
                shell.tab_answered(reply, result);
                shell.reread_checks(cx);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }
    fn tab_answered(&mut self, reply: Reply, result: Result<String, String>) {
        match reply {
            Reply::Posted(tab) => self.tabs.posted(tab, result),
            // asked from outside the pane, whose own note may not be drawn
            Reply::Armada => {
                match &result {
                    Err(why) => self.report(why),
                    Ok(said) => armadas::kept(said)
                        .into_iter()
                        .for_each(|kept| self.report(kept)),
                }
                self.tabs.posted(Tab::Armada, result);
            }
            Reply::Looped => self.tabs.work().looped(result),
            // a refusal, a claim's included, is shown as the command said it
            Reply::Restarted => {
                if let Err(why) = &result {
                    self.report(why);
                }
            }
            // the Repos screen draws what worked from its own read
            Reply::FixPressed(started) => {
                if let Some(repo) = started {
                    self.repos.starting.remove(&repo);
                }
                if let Err(why) = &result {
                    self.report(why);
                }
            }
            Reply::Review(ws) => self.tabs.finished(&ws, &result),
            Reply::Bound(tab) => self.tabs.binding_ran(tab, result),
            Reply::Started { repo, id } => self.tabs.work().started(&repo, &id, result.map(drop)),
        }
    }

    fn reread_checks(&mut self, cx: &Context<'_, Self>) {
        if self.tabs.take_checks_read() {
            self.read_tab(Tab::Checks, cx);
        }
    }

    fn follow_list(&mut self, tab: Tab, outcome: KeyOutcome, cx: &Context<'_, Self>) {
        if tab.lists_prs() && outcome != KeyOutcome::Ignored {
            reviews_host::follow_list(self, cx);
        }
        if tab == Tab::Checks {
            self.follow_checks(outcome, cx);
        }
        if tab == Tab::Armada && outcome != KeyOutcome::Ignored {
            armada_host::reread(self, cx);
        }
        if tab == Tab::Finished && outcome != KeyOutcome::Ignored {
            self.read_picked_unread(cx);
            self.reveal_finished();
        }
    }

    /// Scrolls the Finished list to the picked row.
    fn reveal_finished(&self) {
        let pane = self.tabs.finished_shown();
        if let Some(row) = pane.position() {
            let child = finished_view::list_child(pane, row);
            self.scrolls.panes.finished.scroll_to_item(child);
        }
    }

    fn follow_checks(&mut self, outcome: KeyOutcome, cx: &Context<'_, Self>) {
        self.reread_checks(cx);
        if outcome != KeyOutcome::Ignored {
            checks_view::reveal(
                &self.scrolls.panes.checks,
                self.tabs.checks_shown().cursor(),
            );
        }
    }

    fn pick_checks(&mut self, pick: &ChecksPick, window: &mut Window, cx: &mut Context<'_, Self>) {
        pick.apply(self.tabs.checks());
        // The clicked control holds the focus, where the shell hears no key.
        window.focus(&self.window.focus, cx);
        checks_view::reveal(
            &self.scrolls.panes.checks,
            self.tabs.checks_shown().cursor(),
        );
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        self.reread_checks(cx);
        cx.notify();
    }

    fn tail_log(&self, cx: &Context<'_, Self>) {
        let wanted = self
            .running
            .model
            .log_wanted()
            .filter(|_| self.open_tab() == Some(Tab::Running));
        let Some(path) = wanted else {
            return;
        };
        let read = path.clone();
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { app_log::read(&read) })
                .await;
            this.update(cx, |shell, cx| shell.log_tailed(path, state, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn log_tailed(&mut self, path: PathBuf, state: pr_log::State, cx: &mut Context<'_, Self>) {
        let scroll = &self.running.log_scroll;
        let follow = running::follows(
            self.running.model.log_of(&path).is_none(),
            f32::from(scroll.offset().y),
            f32::from(scroll.max_offset().y),
        );
        if self.running.model.tailed(path, state) {
            if follow {
                self.running.log_scroll.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn binding_prompt_key(
        &mut self,
        tab: Tab,
        keystroke: &gpui::Keystroke,
        cx: &Context<'_, Self>,
    ) -> bool {
        if !self.tabs.prompting(tab) {
            return false;
        }
        self.tabs
            .prompt_key(tab, &key_of(keystroke), keystroke.key_char.as_deref());
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        true
    }

    fn running_key(
        &mut self,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> KeyOutcome {
        let (outcome, intent) = self.running.model.key(key);
        self.running.follow();
        if let Some(intent) = intent {
            self.run_running(intent, window, cx);
        } else {
            self.tail_log(cx);
        }
        outcome
    }

    fn requests_key(
        &mut self,
        key: &Key,
        typed: Option<&str>,
        cx: &Context<'_, Self>,
    ) -> KeyOutcome {
        requests_side::settle(self);
        let (outcome, job) = self.requests.key(key, typed);
        if let Some(url) = self.requests.take_link() {
            cx.open_url(&url);
        }
        if let Some(job) = job {
            Self::run_job(job, cx);
        }
        outcome
    }

    /// True when the pane used it.
    fn tab_key(
        &mut self,
        tab: Tab,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let key = &key_of(keystroke);
        if self.binding_prompt_key(tab, keystroke, cx)
            || settings_host::find_key(self, tab, &key.name, window, cx)
        {
            return true;
        }
        if tab == Tab::Prs && reviews_host::review_diff_key(self, key, cx) {
            reviews_host::ask_thread_write(self, window, cx);
            return true;
        }
        if tab == Tab::Prs
            && !matches!(key.name.as_str(), "q" | "escape")
            && !self.reviews.diff.full()
            && self.controller.expand_reviews()
        {
            cx.notify();
            return true;
        }
        let window_before = self.tabs.perf_shown().window();
        let view_before = self.tabs.perf_shown().view_shown();
        let sort_before = self.perf_sort();
        let outcome = if tab == Tab::Running {
            self.running_key(key, window, cx)
        } else {
            let outcome = self.tabs.key(tab, key);
            if let Some((from, call)) = self.tabs.take_call() {
                self.post_tab_call(from, call, cx);
            }
            self.follow_list(tab, outcome, cx);
            if let Some(goto) = self.tabs.take_open() {
                self.follow(goto, window, cx);
            }
            outcome
        };
        if tab == Tab::Perf && outcome == KeyOutcome::Consumed {
            self.after_perf(window_before, view_before, sort_before, cx);
            self.sync_perf_filter(window, cx);
        }
        if tab == Tab::Work {
            work_host::after_work(self, outcome == KeyOutcome::Consumed, window, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_tab(tab, window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    fn pick_perf(
        &mut self,
        pick: &perf_view::Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let window_before = self.tabs.perf_shown().window();
        let view_before = self.tabs.perf_shown().view_shown();
        let sort_before = self.perf_sort();
        pick.apply(self.tabs.perf());
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        self.after_perf(window_before, view_before, sort_before, cx);
        self.sync_perf_filter(window, cx);
        cx.notify();
    }

    /// Shows the pane's filter in the field, which a view change clears.
    fn sync_perf_filter(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let typed = self.tabs.perf_shown().filter().to_owned();
        if self.frames.perf_widgets.filter.read(cx).value() != typed {
            self.frames
                .perf_widgets
                .filter
                .update(cx, |field, cx| field.set_value(typed, window, cx));
        }
        if self.tabs.perf().take_filter_focus() {
            let field = self.frames.perf_widgets.filter.focus_handle(cx);
            window.focus(&field, cx);
        }
    }

    fn perf_sort(&self) -> Option<TableSort> {
        self.tabs.perf_shown().table().and_then(|table| table.sort)
    }

    fn after_perf(
        &mut self,
        window_before: PerfWindow,
        view_before: PerfView,
        sort_before: Option<TableSort>,
        cx: &Context<'_, Self>,
    ) {
        let moved = self.tabs.perf_shown().view_shown() != view_before;
        if moved {
            self.frames.perf_widgets.scrolls.rewind();
        }
        if let Some(table) = self.tabs.perf_shown().table() {
            if let Some(at) = table.selected {
                self.frames
                    .perf_widgets
                    .scrolls
                    .list
                    .scroll_to_item(at, ScrollStrategy::Nearest);
            }
            if let Some(sort) = table.sort.filter(|_| moved || table.sort != sort_before) {
                table_view::reveal_column(
                    &self.frames.perf_widgets.scrolls.columns,
                    &table.columns,
                    sort.column,
                );
            }
        }
        if self.tabs.perf_shown().dashboard().is_some() {
            self.frames.perf_widgets.scrolls.rows.scroll_to_item(
                match self.tabs.perf_shown().section() {
                    0 => 0,
                    at => at.saturating_add(1),
                },
            );
        }
        if self.tabs.perf_shown().window() != window_before {
            self.read_tab(Tab::Perf, cx);
        }
        if self.tabs.perf().take_reload() {
            self.reload_perf(cx);
        }
    }

    fn reload_perf(&mut self, cx: &Context<'_, Self>) {
        let Some(daemon) = self.reach.daemon.clone().filter(|daemon| !daemon.is_down()) else {
            self.report(DOWN);
            return;
        };
        cx.spawn(async move |this, cx| {
            let posted = cx
                .background_executor()
                .spawn(async move { daemon.post(PERF_REFRESH) })
                .await;
            this.update(cx, |shell, cx| shell.reloaded_perf(posted.err(), cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn reloaded_perf(
        &mut self,
        failed: Option<impl std::fmt::Display>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(error) = failed {
            self.report(format!("Refresh: {error}"));
            cx.notify();
        }
        self.read_tab(Tab::Perf, cx);
    }

    /// The requests view holds what waits for a decision: config changes, requests and plans.
    fn requests_read(&mut self, body: Result<String, FetchError>) -> bool {
        let rules = self.proposals.apply_rules(body.clone());
        let plans = body
            .as_deref()
            .is_ok_and(|body| artifacts_host::plan_view::requests_read(self, body));

        self.requests.apply(body) || rules || plans
    }

    /// None when it took the read, else gives the event back.
    fn on_overlay_read(&mut self, event: Event, cx: &mut Context<'_, Self>) -> Option<Event> {
        let changed = match event {
            Event::Read(ViewKey::Armadas, body) => {
                let looped = body
                    .as_ref()
                    .is_ok_and(|text| self.tabs.work().apply_armadas(text));
                self.tab_read(&ViewKey::Armadas, body, cx);
                armada_host::reread(self, cx);

                looped
            }
            Event::Read(ViewKey::Review, body) => self.reviews.pane.apply(body),
            Event::Read(ViewKey::Proposals, body) => self.proposals.apply(body),
            Event::Read(ViewKey::Milestones, body) => self.menus.milestones.apply(body.ok()),
            Event::Read(ViewKey::Requests, body) => self.requests_read(body),
            Event::Read(ViewKey::Thread, body) => self.thread_read(body),
            Event::Read(ViewKey::Components, body) => {
                let found = body
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .map(Rc::new);
                std::mem::replace(&mut self.link.components, found) != self.link.components
            }
            Event::ChecksStale { queue } => self.checks_stale(queue, cx),
            Event::Read(key @ (ViewKey::Apps | ViewKey::Procs), body) => {
                let changed = if key == ViewKey::Procs {
                    self.tab_read(&key, body, cx);
                    false
                } else {
                    self.apps_read(&key, &body, cx)
                };
                self.tail_log(cx);
                changed
            }
            Event::AppLogs => {
                self.tail_log(cx);
                false
            }
            Event::Read(key @ (ViewKey::Prs(_) | ViewKey::Checks | ViewKey::Bindings), body) => {
                self.tab_read(&key, body, cx);
                false
            }
            Event::Read(key @ ViewKey::WsChecks(_), body) => {
                (self.tops.shown.as_mut().or(self.tops.parked.as_mut()))
                    .is_some_and(|top| top.checks.read(&key, &body))
            }
            Event::Read(ViewKey::Worklist, body) => {
                self.tab_read(&ViewKey::Worklist, body.clone(), cx);
                return Some(Event::Read(ViewKey::Worklist, body));
            }
            Event::Stale(ViewKey::Feedback(ws)) => {
                feedback_host::stale(self, &ws, cx);
                false
            }
            Event::Stale(ViewKey::Held(ws)) => findings_glue::changed(self, &ws),
            Event::Stale(ViewKey::Stats) => {
                if self.open_tab() == Some(Tab::Perf) {
                    self.read_view(ViewKey::Stats, cx);
                    self.read_view(ViewKey::Perf(self.tabs.perf_shown().window()), cx);
                }
                false
            }
            Event::Stale(ViewKey::Automation(_)) => self.reread_open(Tab::Audit, cx),
            Event::Stale(ViewKey::Releases) => self.reread_open(Tab::Changelog, cx),
            Event::Stale(ViewKey::Settings) => {
                self.reread_open(Tab::Settings, cx) || self.reread_open(Tab::Welcome, cx)
            }
            Event::Stale(key @ (ViewKey::Repos | ViewKey::Checkout(_))) => {
                repos_host::stale(self, &key, cx)
            }
            Event::Stale(ViewKey::Finished) => self.reread_open(Tab::Finished, cx),
            Event::Stale(key) if key.of_a_finished_pick() => {
                if self.open_tab() == Some(Tab::Finished)
                    && self.tabs.finished_shown().view_keys().contains(&key)
                {
                    self.read_view(key, cx);
                }
                false
            }
            Event::Stale(ViewKey::Artifacts(ws)) => {
                artifacts_host::stale(self, ws.as_deref(), cx);
                false
            }
            // the screensaver reads it while it shows
            Event::Stale(ViewKey::Departures) => false,
            Event::Stale(key) => {
                if self.open_tab() == Some(Tab::Running) {
                    self.read_view(key, cx);
                }
                false
            }
            Event::ServerOlder(older) => lines_view::set_server_older(older),
            Event::Focus => self.link.focus.read(),
            other @ (Event::Read(..) | Event::Note(_) | Event::Stream(_)) => return Some(other),
        };
        if changed {
            cx.notify();
        }

        None
    }

    /// False, since only the read it asks for can change what is shown.
    fn checks_stale(&self, queue: bool, cx: &Context<'_, Self>) -> bool {
        if self.layers.overlay == Overlay::Tab(Tab::Checks)
            && self.tabs.checks_shows_queue() == queue
        {
            self.read_tab(Tab::Checks, cx);
        }
        let perf = self.tabs.perf_shown();
        if !queue && self.layers.overlay == Overlay::Tab(Tab::Perf) {
            self.read_view(perf.runs_key(), cx);
        }
        false
    }

    fn on_column_read(&mut self, event: Event, cx: &mut Context<'_, Self>) -> Option<Event> {
        if let Event::Read(ViewKey::Turns(ws), body) = event {
            let top = self.tops.shown.as_mut().or(self.tops.parked.as_mut());
            let shown = top.filter(|top| top.host.ws() == ws);
            if shown.is_some_and(|top| top.turns.apply(body)) {
                cx.notify();
                self.reload_after_turn(ws, cx);
            }
            return None;
        }
        if let Event::Read(ViewKey::Agent(ws), body) = event {
            match body {
                Ok(text) if ws == ORCHESTRATOR => self.apply_orchestrator(&text, cx),
                Ok(text) => self.apply_agent(ws, text, cx),
                Err(_) => {}
            }
            return None;
        }

        if let Event::Stale(ViewKey::Chat(ws)) = event {
            sdk_view::changed(self, &ws, cx);
            return None;
        }

        if let Event::Read(ViewKey::DiffPanel(ws), body) = event {
            if let Ok(text) = body
                && panel_glue::read(self, &ws, &text, cx)
            {
                cx.notify();
            }
            return None;
        }

        Some(event)
    }

    fn apply_orchestrator(&mut self, view: &str, cx: &mut Context<'_, Self>) {
        let undone = |facts: &orchestrator::Facts| facts.settings()?.error.clone();
        // an error already stored at the first read was reported when it happened
        let first = self.thread.facts.settings().is_none();
        let before = undone(&self.thread.facts);
        if self.thread.facts.apply(view) {
            if !first
                && let Some(why) = undone(&self.thread.facts)
                && before.as_ref() != Some(&why)
            {
                self.report(why);
            }
            cx.notify();
        }
    }

    fn apply_agent(&mut self, ws: String, view: String, cx: &mut Context<'_, Self>) {
        if self.heading.apply_agent(&view) {
            cx.notify();
        }
        self.revive_agent(cx);
        self.reload_after_agent(ws, view, cx);
    }

    fn reload_after_turn(&mut self, ws: String, cx: &Context<'_, Self>) {
        if self.diff.column.stale_after_turn(&ws) {
            self.reload_diff(ws, cx);
        }
    }

    fn reload_after_agent(&mut self, ws: String, view: String, cx: &Context<'_, Self>) {
        if self.diff.column.stale_after_agent(&ws, view) {
            self.reload_diff(ws, cx);
        }
    }

    /// Redraws only on a change.
    fn on_event(&mut self, event: Event, cx: &mut Context<'_, Self>) {
        screensaver_host::on_event(self, &event, cx);
        let Some(event) = self.on_overlay_read(event, cx) else {
            return;
        };
        if let Event::Stream(signal) = event {
            link_glue::on_stream(self, signal, cx);
            return;
        }
        let Some(event) = self.on_column_read(event, cx) else {
            return;
        };
        if let Event::Read(
            key @ (ViewKey::Tasks(_) | ViewKey::Inbox(_) | ViewKey::Feedback(_)),
            body,
        ) = event
        {
            self.tab_read(&key, body, cx);
            return;
        }
        if let Event::Read(ViewKey::Sidebar, body) = &event {
            self.tabs.apply(&ViewKey::Sidebar, body.clone());
            armada_host::reread(self, cx);
            let failure = match body {
                Ok(text) => self.take_sidebar(text, cx).err(),
                Err(error) => Some(format!("Server: {error}")),
            };
            if failure.is_none() {
                self.sync_top(cx);
                self.revive_agent(cx);
                header_host::reread_peek(self, cx);
            }
            self.set_list_state(failure.map_or(ListState::Ready, ListState::Failed), cx);
            self.suggest_when_empty(cx);
            return;
        }
        if let Event::Read(ViewKey::Worklist, Err(error)) = &event
            && self.controller.workspaces().focused().is_none()
        {
            self.set_list_state(ListState::Failed(format!("Server: {error}")), cx);
        }
        if let Event::Read(ViewKey::Top(ws), Ok(text)) = &event
            && self.controller.workspaces().focused() == Some(ws.as_str())
        {
            self.controller.apply_top(text).unwrap_or_default();
            more_host::read_menu(self, ws, cx);
        }
        let top = self.tops.shown.as_mut().or(self.tops.parked.as_mut());
        if top.is_some_and(|top| top.host.apply(event)) {
            cx.notify();
        }
    }

    /// Reads the work list while the list is empty and nothing is suggested; later changes arrive on their own.
    fn suggest_when_empty(&self, cx: &Context<'_, Self>) {
        if self.link.list == ListState::Ready
            && self.controller.workspaces().cards().is_empty()
            && self.controller.suggested().is_empty()
        {
            self.read_view(ViewKey::Worklist, cx);
        }
    }

    fn disconnected_banner(&self, cx: &Context<'_, Self>) -> Option<impl IntoElement + use<>> {
        if !self.link.down() || self.link.stream.is_none() {
            return None;
        }
        Some(banner(
            Banner {
                explanation: self.link.explanation(&TimeZone::system()),
                tries: self.link.tries(),
                open_log: Box::new(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.open_server_log();
                    cx.notify();
                })),
                reconnect: Box::new(cx.listener(|this, _: &ClickEvent, _, _| {
                    let list = this.link.stream.as_ref().map(|(link, _)| link);
                    let top = this.tops.shown.as_ref().and_then(|top| top.link.as_ref());
                    for link in list.into_iter().chain(top) {
                        link.retry.send(()).unwrap_or_default();
                    }
                })),
            },
            &self.launched.theme,
        ))
    }

    fn open_server_log(&mut self) {
        let dir = self.launched.root.join(".overbridge").join("logs");
        let failed = server_log::newest(&dir).map_or_else(
            || Some(format!("No server log under {}", dir.display())),
            |log| {
                open_link(&log.to_string_lossy())
                    .err()
                    .map(|error| error.to_string())
            },
        );
        if let Some(message) = failed {
            self.report(message);
        }
    }

    fn status_bar(&self, cx: &Context<'_, Self>) -> StatusBar {
        let limits = status_bar::limits(
            self.controller.workspaces().server(),
            status_bar::epoch_ms(),
        );

        let mains = self.controller.workspaces().server().mains.clone();

        StatusBar::new(
            StatusFacts {
                server: self.link.state(),
                heard: Rc::clone(&self.link.heard),
                components: self.link.components.clone(),
                build: daemon::own_build(),
                mains,
                apps: self.link.apps,
                limits,
                errors: self.reports.errors.newest().cloned().collect(),
                unseen: changelog_host::unseen(self),
            },
            &self.launched.theme,
        )
        .on_press(STATUS_CHANGELOG, {
            let shell = cx.entity().downgrade();
            move |window, cx| {
                let _gone = shell.update(cx, |shell, cx| changelog_host::toggle(shell, window, cx));
            }
        })
        .on_open({
            let shell = cx.entity().downgrade();
            move |screen, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.show(screen, window, cx));
            }
        })
        .on_repo({
            let shell = cx.entity().downgrade();
            move |repo, window, cx| {
                let repo = repo.to_owned();
                let _gone = shell.update(cx, |shell, cx| shell.go_to_repo(repo, window, cx));
            }
        })
    }

    /// Taken before the panes, so a focused terminal never passes the key on to its agent.
    fn close_needed_on_escape(&mut self, event: &KeyDownEvent) -> bool {
        let closes = (self.menus.needed.open || self.menus.milestones.open)
            && key_of(&event.keystroke).name == "escape";
        if closes {
            self.menus.needed.open = false;
            self.menus.milestones.open = false;
        }

        closes
    }

    fn needed_items(&self) -> Vec<Needed> {
        let prs = self.tabs.prs();
        let question = self
            .thread
            .question()
            .or_else(|| self.thread.facts.waits().map(str::to_owned));

        needed::needed(&needed::Sources {
            cards: self.controller.workspaces().cards(),
            question: question.as_deref(),
            ready: prs.ready_to_merge().collect(),
            gated: prs.gated().collect(),
            reviews: prs.to_review().collect(),
        })
    }

    fn open_needed(&mut self, item: &Needed, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.menus.needed.open = false;
        self.open_spot(&item.target, window, cx);
    }

    fn open_spot(&mut self, spot: &Spot, window: &mut Window, cx: &mut Context<'_, Self>) {
        match spot {
            Spot::Workspace(ws) => self.follow(Goto::Workspace(ws.clone()), window, cx),
            Spot::Url(url) => self.follow(Goto::Url(url.clone()), window, cx),
            Spot::Orchestrator => {
                if let Some(screen) = SCREENS
                    .iter()
                    .find(|row| row.tab == Some(Tab::Orchestrator))
                {
                    self.show_screen(screen, window, cx);
                }
            }
        }
        cx.notify();
    }

    fn close_needed_from_outside(&mut self, cx: &mut Context<'_, Self>) {
        if !self.menus.needed.over_button {
            self.menus.needed.open = false;
            cx.notify();
        }
    }

    fn open_next_needed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let items = self.needed_items();
        let Some(item) = needed::after(&items, self.menus.needed.last.as_ref()) else {
            self.reports.notice = Some("Nothing needs you".to_owned());
            cx.notify();
            return;
        };
        self.menus.needed.last = Some(item.clone());
        self.open_needed(item, window, cx);
    }

    /// Runs as a frame starts, since every read that changes the list draws one.
    fn watch_needed(&mut self, cx: &Context<'_, Self>) {
        let items = self.needed_items();
        if self.menus.needed.bell.read(&items) {
            self.menus.needed.timer = Some(bell_timer(cx));
        }
    }

    /// False once the flash is over.
    fn bell_tick(&mut self, cx: &mut Context<'_, Self>) -> bool {
        cx.notify();
        self.menus.needed.bell.tick()
    }

    fn needed_button(&self, cx: &Context<'_, Self>) -> Stateful<Div> {
        let count = self.needed_items().len();
        let shell = cx.entity().downgrade();
        let hover = shell.clone();

        div()
            .id("needed-hover")
            .flex_none()
            .on_hover(move |&over, _, cx| {
                let _gone = hover.update(cx, |shell, _| shell.menus.needed.over_button = over);
            })
            .child(
                Button::new("title-needed", count.to_string(), &self.launched.theme)
                    .icon(Lucide::Bell)
                    .variant(Variant::Bell(self.menus.needed.bell.look()))
                    .on_press(TITLE_NEEDED, move |_, _, cx| {
                        let _gone = shell.update(cx, |shell, cx| {
                            shell.menus.needed.open = !shell.menus.needed.open;
                            cx.notify();
                        });
                    }),
            )
    }

    fn milestones_button(&self, cx: &Context<'_, Self>) -> Stateful<Div> {
        let shell = cx.entity().downgrade();
        let hover = shell.clone();

        div()
            .id("milestones-hover")
            .flex_none()
            .on_hover(move |&over, _, cx| {
                let _gone = hover.update(cx, |shell, _| shell.menus.milestones.over_button = over);
            })
            .child(
                Button::new("title-milestones", "", &self.launched.theme)
                    .icon(Lucide::Milestone)
                    .on_press(TITLE_MILESTONES, move |_, _, cx| {
                        let _gone = shell.update(cx, |shell, cx| {
                            shell.menus.milestones.open = !shell.menus.milestones.open;
                            cx.notify();
                        });
                    }),
            )
    }

    fn press_milestones(
        &mut self,
        press: milestones_view::Press,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match press {
            milestones_view::Press::Close if self.menus.milestones.over_button => return,
            milestones_view::Press::Close => self.menus.milestones.open = false,
            milestones_view::Press::Open(spot) => {
                self.menus.milestones.open = false;
                self.open_spot(&spot, window, cx);
            }
        }
        cx.notify();
    }

    fn milestones_layer(&self, cx: &Context<'_, Self>) -> Option<Deferred> {
        self.menus.milestones.open.then(|| {
            let shell = cx.entity().downgrade();
            let on_press: milestones_view::OnPress = Rc::new(move |press, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.press_milestones(press, window, cx));
            });
            let listed: Vec<&str> = self
                .controller
                .workspaces()
                .cards()
                .iter()
                .map(|card| card.ws.as_str())
                .collect();
            let now = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map_or(0, |since| {
                    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
                });
            let lines = self
                .menus
                .milestones
                .entries
                .iter()
                .map(|entry| milestones::line(entry, now, &listed))
                .collect();

            deferred(
                div()
                    .absolute()
                    .top(px(f32::from(size::TITLE_BAR)))
                    .right(px(f32::from(space::S8)))
                    .child(milestones_view::panel(
                        lines,
                        &self.launched.theme,
                        &on_press,
                    )),
            )
        })
    }

    /// Under the title bar's right end, over the panes.
    fn needed_layer(&self, cx: &Context<'_, Self>) -> Option<Deferred> {
        self.menus.needed.open.then(|| {
            let shell = cx.entity().downgrade();
            let on_press: needed_view::OnPress = Rc::new(move |press, window, cx| {
                let _gone = shell.update(cx, |shell, cx| match press {
                    needed_view::Press::Close => shell.close_needed_from_outside(cx),
                    needed_view::Press::Open(item) => shell.open_needed(&item, window, cx),
                });
            });

            deferred(
                div()
                    .absolute()
                    .top(px(f32::from(size::TITLE_BAR)))
                    .right(px(f32::from(space::S8)))
                    .child(needed_view::panel(
                        &self.needed_items(),
                        &self.launched.theme,
                        &on_press,
                    )),
            )
        })
    }

    fn follow(&mut self, goto: Goto, window: &mut Window, cx: &mut Context<'_, Self>) {
        match goto {
            Goto::Url(url) => cx.open_url(&url),
            Goto::Workspace(ws) if self.controller.open_workspace(&ws) => {
                self.go_to(&ws, window, cx);
            }
            Goto::Workspace(ws) => {
                self.reports.notice = Some(format!("Workspace {ws} is not listed"));
            }
            Goto::Finished(ws) => {
                self.tabs.finished_pane().want(&ws);
                self.finished.clear(window, cx);
                self.show(Screen::Finished, window, cx);
                self.read_picked_unread(cx);
            }
            Goto::WorkspaceOr(ws, url) => {
                let goto = if self.controller.open_workspace(&ws) {
                    Goto::Workspace(ws)
                } else {
                    Goto::Url(url)
                };
                self.follow(goto, window, cx);
            }
        }
    }

    fn go_to(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.controller.open_workspace(ws) {
            return;
        }
        // Whatever covers the tab would hide the pane the keyboard goes to.
        if self.layers.overlay.covers() {
            self.layers.overlay = Overlay::None;
        }
        self.diff.over.full = None;
        self.diff.column.close_full(ws);
        self.diff.error = None;
        self.focus_top(false);
        self.focus_turns(false);
        self.sync_top(cx);
        self.focus_tab(window, cx);
        cx.notify();
    }

    fn take_sidebar(&mut self, body: &str, cx: &mut Context<'_, Self>) -> Result<(), String> {
        let changed = self
            .controller
            .apply_sidebar(body)
            .map_err(|error| format!("bad workspace list: {error}"))?;
        if changed {
            self.forget_unlisted();
            self.keep_picked(None);
            cx.notify();
        }

        Ok(())
    }

    /// Shows the workspace that needs you most, in the order of `needed.rs`; see [`Workspaces::open_own`] for none.
    fn pick_fleet(&mut self, closed: Option<&str>) {
        let needed = self.needed_items();
        let wanted = needed
            .iter()
            .filter(|item| item.section != needed::Section::Reviews)
            .filter_map(|item| match &item.target {
                Spot::Workspace(ws) => Some(ws.as_str()),
                Spot::Orchestrator | Spot::Url(_) => None,
            });
        self.controller.open_own(wanted, closed);
    }

    /// Picks only with nothing shown, so a list read never moves the selection, and never behind a screen that lists PRs.
    fn keep_picked(&mut self, closed: Option<&str>) {
        if self.controller.workspaces().focused().is_none()
            && !self.open_tab().is_some_and(Tab::lists_prs)
        {
            self.pick_fleet(closed);
        }
    }

    /// Drops what is held for a workspace the list no longer names.
    fn forget_unlisted(&mut self) {
        let listed: HashSet<String> = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .map(|card| card.ws.clone())
            .collect();
        let listed = |workspace: &str| listed.contains(workspace);
        self.panes.retain(listed);
        self.diff.diffs.retain(listed);
        self.diff.column.retain(listed);
        self.composers.retain(listed);
        self.diff
            .over
            .switches
            .retain(|workspace, _| listed(workspace));
        self.diff.over.back.retain(|workspace, _| listed(workspace));
    }

    fn set_list_state(&mut self, state: ListState, cx: &mut Context<'_, Self>) {
        if self.link.list == state {
            return;
        }
        self.link.list = state;
        cx.notify();
    }

    /// The pane's keys go to it while it has the keyboard.
    fn route_to_top(&mut self, key: &Key) -> bool {
        self.tops.focused
            && self
                .tops
                .shown
                .as_mut()
                .is_some_and(|top| top.host.key(key) == KeyOutcome::Consumed)
    }

    /// Taken before any pane so a focused terminal never sees it.
    fn on_palette_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let key = key_of(&event.keystroke);
        if key_name(&key) != OPEN_PALETTE {
            return false;
        }
        self.open_palette(window, cx);
        true
    }

    fn open_palette(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.controller.disarm();
        if self.layers.cover == Cover::Shortcuts {
            self.layers.cover = Cover::None;
        }
        let leader = self.controller.leader_name();
        let workspaces = self.controller.workspaces();
        let listed: Vec<_> = workspaces
            .cards()
            .iter()
            .map(|card| (card.ws.as_str(), card.iceboxed))
            .collect();
        let (commands, buttons) = self.controller.commands();
        let armadas: Vec<_> = workspaces
            .armadas()
            .iter()
            .filter_map(armadas::pause_entry_of)
            .collect();
        let model = palette_model::model(&palette_model::State {
            here: self.place(),
            leader: leader.as_deref(),
            workspaces: &listed,
            armadas: &armadas,
            focused: workspaces.focused().is_some(),
            cursor: if workspaces.on_fold() {
                palette_model::Cursor::Fold
            } else if workspaces.selected().is_some() {
                palette_model::Cursor::Card
            } else {
                palette_model::Cursor::Nowhere
            },
            typing: self.typing(),
            tabs: workspaces.tabs().len(),
            waiting: workspaces
                .cards()
                .iter()
                .filter(|card| card.activity == Activity::Waiting && !card.iceboxed)
                .count(),
            covered: self.layers.overlay.covers(),
            server: self.link.state(),
            setup: palette_model::Setup {
                chat: self.chat.enabled,
                editor: std::env::var_os("OB_GUI_EDIT").is_some_and(|file| !file.is_empty()),
            },
            commands,
            buttons,
            header: &header_host::header_entries(self),
            more: &workspaces
                .focused()
                .map_or_default(|ws| more_host::more_rows(self, ws)),
        });
        let palette = cx.new(|cx| {
            CommandPalette::new(
                model.groups,
                self.layers.recents.clone(),
                &self.launched.theme,
                window,
                cx,
            )
            .without_new_thread()
        });
        let picked = cx.subscribe_in(&palette, window, |_, _, chosen, window, cx| {
            let command_palette::Chosen::Entry(id) = chosen else {
                return;
            };
            let id = id.clone();
            let shell = cx.entity();
            // The dialog gives the keyboard back as it closes, so the choice runs after that.
            window.defer(cx, move |window, cx| {
                shell.update(cx, |shell, cx| shell.run_entry(&id, window, cx));
            });
        });
        self.layers.palette = Some(PaletteState {
            choices: model.choices,
            _picked: picked,
        });
        CommandPalette::open(&palette, window, cx);
    }

    fn run_entry(&mut self, id: &SharedString, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(choice) = self
            .layers
            .palette
            .take()
            .and_then(|mut palette| palette.choices.remove(id.as_ref()))
        else {
            return;
        };
        self.layers.recents.retain(|recent| recent != id);
        self.layers.recents.insert(0, id.clone());
        self.layers.recents.truncate(RECENTS);
        self.reports.notice = None;
        if matches!(choice, Choice::Command(Target::Tab(_))) || id.starts_with("ws:") {
            self.layers.cover = Cover::None;
            self.diff.over.full = None;
        }
        match choice {
            Choice::Key(key) => self.replay(&key, window, cx),
            Choice::List(key) => self.press_in_list(&key, window, cx),
            Choice::Command(Target::Tab(name)) => {
                if let Some(tab) = Tab::from_name(&name).filter(|tab| self.open_tab() != Some(*tab))
                {
                    self.toggle_tab(tab, window, cx);
                }
            }
            Choice::Command(target) => {
                let outcome = self.controller.choose(target);
                self.carry_out(outcome, window, cx);
            }
            Choice::Header(action) => header_host::header_action(self, action, cx),
            Choice::NewWorkspace => new_workspace::open(self, window, cx),
            Choice::NewAdminWorkspace => act_dialogs::admin(self, window, cx),
            Choice::Screensaver => screensaver_host::open(self, window, cx),
            Choice::Findings => findings_glue::open(self, window, cx),
            Choice::CiPanel => {
                self.diff.over.full = None;
                content_host::show(self, Content::Ci, cx);
            }
            Choice::Requests => {
                self.diff.over.full = None;
                requests_side::show(self, window, cx);
            }
            Choice::Proposals => {
                self.diff.over.full = None;
                proposals_side::show(self, window, cx);
            }
            Choice::PauseArmada { name, pause } => self.pause_armada(&name, pause, cx),
            Choice::More(what) => {
                if let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) {
                    more_host::more_action(self, &ws, &what, window, cx);
                }
            }
            // Numbered by the list as it is now, which may differ from what the entry showed.
            Choice::Workspace(ws) => match self.number_of(&ws) {
                Some(number) => self.replay(&format!("alt-{number}"), window, cx),
                None => self.go_to(&ws, window, cx),
            },
        }
        cx.notify();
    }

    fn number_of(&self, ws: &str) -> Option<usize> {
        (1..=9)
            .zip(
                self.controller
                    .workspaces()
                    .cards()
                    .iter()
                    .filter(|card| !card.iceboxed),
            )
            .find_map(|(number, card)| (card.ws == ws).then_some(number))
    }

    /// As if typed with the keyboard on the window.
    fn replay(&mut self, key: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(keystroke) = palette_model::keystroke(key) else {
            return;
        };
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        // The button key that follows is taken wherever the keyboard is, so the leader leaves it there.
        if self.on_leader(&event, window, cx) {
            return;
        }
        window.focus(&self.window.focus, cx);
        self.leave_full_diff(&event);
        if !(self.on_pane_chord(&event, window, cx) || self.on_tab_chord(&event, window, cx)) {
            self.on_key(&event, window, cx);
        }
    }

    /// Whatever pane has the keyboard.
    fn press_in_list(&mut self, key: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(keystroke) = palette_model::keystroke(key) else {
            return;
        };
        let from_list = self.list_has_keyboard(window);
        self.layers.cover = Cover::None;
        self.layers.overlay = Overlay::None;
        // The key acts on the list Fleet shows, before a frame has said so.
        self.sync_screen();
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.window.focus, cx);
        self.press_list(&key_of(&keystroke), window, cx);
        if !from_list && !self.search.typing(window, cx) && !self.controller.awaiting_confirm() {
            self.focus_pane(window, cx);
        }
    }

    fn report(&mut self, message: impl AsRef<str>) {
        self.reports
            .errors
            .push(status_bar::epoch_ms(), message.as_ref());
    }

    fn list_note(&self) -> Option<Div> {
        self.reports.notice.as_ref().map(|message| {
            div()
                .px(px(PAD))
                .text_color(rgb(self.launched.theme.color(Token::InkMuted).hex()))
                .child(message.clone())
        })
    }

    fn gallery_layer(&self) -> Option<Stateful<Div>> {
        (self.layers.cover == Cover::Gallery).then(|| {
            let rows = gallery::rows(
                &self.launched.theme,
                self.reach.stub.is_some(),
                self.frames.stats.renders(),
                self.frames.stats.p95_micros(),
            );
            div()
                .id("gallery")
                .absolute()
                .size_full()
                .occlude()
                .overflow_y_scroll()
                .track_scroll(&self.scrolls.gallery)
                .bg(rgb(self.launched.theme.color(Token::Deck).hex()))
                .child(component_gallery::section(&self.launched.theme))
                .child(lines_view::listed(&rows, &self.launched.theme))
        })
    }

    /// Shell colours and open diff panes change at once; terminal panes only when started from now on.
    fn apply_theme(&mut self, theme: Theme, cx: &mut Context<'_, Self>) {
        self.diff.diffs.set_theme(theme.clone());
        self.reviews.diff.set_theme(theme.clone());
        if let Some(pane) = self.finished.whole.pane.as_mut() {
            pane.set_theme(theme.clone());
        }
        proposals_side::set_theme(self, &theme);
        kit::apply(&theme, cx);
        self.panes.terminals.set_theme(theme.clone());
        self.launched.theme = theme;
        cx.notify();
    }

    fn press_button(&mut self, button: &str, cx: &mut Context<'_, Self>) {
        if let Some(theme) = gallery::theme_of(button) {
            self.apply_theme(theme, cx);
            return;
        }
        if button == SHORTCUTS {
            self.show_shortcuts();
            self.layers.shortcuts_by_key = false;
            return;
        }
        if button == gallery::TOGGLE {
            self.layers.cover = if self.layers.cover == Cover::Gallery {
                Cover::None
            } else {
                Cover::Gallery
            };
            return;
        }
        if let Some(scenario) = stub::scenario_of(button) {
            self.reports.notice = self.reach.stub.as_ref().map(|server| {
                server.switch(scenario);
                self.panes.use_host(server.session_sock());
                format!("Scenario: {}", scenario.name())
            });
            if self.reach.stub.is_some() {
                sdk_view::stubbed(scenario, self.launched.settings.sock.clone(), cx);
            }
            return;
        }
        if let Some(top) = self.tops.shown.as_mut() {
            top.host.press(button);
        } else {
            writeln!(std::io::stderr(), "ob-gui: press {button}").unwrap_or_default();
        }
    }

    fn perf_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let pick: perf_view::OnPick = Rc::new(move |pick, window, cx| {
            shell
                .update(cx, |shell, cx| shell.pick_perf(&pick, window, cx))
                .unwrap_or_default();
        });
        let pane = self.tabs.perf_shown();
        let header =
            perf_view::header(pane, &self.launched.theme, &self.frames.perf_widgets, &pick);
        let inset = f32::from(size::PERF_NAV);
        perf_view::screen(
            pane,
            &self.launched.theme,
            &self.frames.perf_widgets,
            header_row::draw(self, "perf", header, inset, cx),
            &pick,
        )
    }

    fn checks_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let pick: checks_view::OnPick = Rc::new(move |pick, window, cx| {
            shell
                .update(cx, |shell, cx| shell.pick_checks(&pick, window, cx))
                .unwrap_or_default();
        });
        let shown = self.tabs.checks_shown().screen();
        let header = checks_view::header(&shown, &self.launched.theme, &pick);
        checks_view::screen(
            &shown,
            &self.launched.theme,
            &self.scrolls.panes.checks,
            header_row::draw(self, "checks", header, 0.0, cx),
            &pick,
        )
    }

    fn overlay_area(
        &mut self,
        window: &Window,
        detail_width: Option<f32>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if self.layers.overlay != Overlay::Tab(Tab::Work) {
            self.tabs.work().cancel_pick();
        }
        if self.layers.overlay == Overlay::Tab(Tab::Orchestrator) {
            return Some(self.orchestrator_area(window, cx));
        }
        if self.layers.overlay == Overlay::Review
            && let Some(area) = reviews_host::review_chunk_area(self, window, cx)
        {
            return Some(area);
        }
        let rows = match self.layers.overlay {
            Overlay::Review => self.reviews.pane.lines(),
            Overlay::Tab(Tab::Running) => return Some(self.running_area(window, cx)),
            Overlay::Tab(Tab::Perf) => return Some(self.perf_area(cx)),
            Overlay::Tab(Tab::Finished) => return Some(self.finished_area(cx)),
            Overlay::Tab(Tab::Audit) => return Some(self.audit_area(cx)),
            Overlay::Tab(Tab::Armada) => return Some(armada_host::area(self, cx)),
            Overlay::Tab(Tab::Changelog) => return Some(changelog_host::area(self, cx)),
            Overlay::Tab(Tab::Settings) => return Some(settings_host::area(self, window, cx)),
            Overlay::Tab(Tab::Welcome) => return Some(welcome_host::area(self, cx)),
            Overlay::Tab(Tab::Repos) => return Some(repos_host::area(self, cx)),
            // the list draws no header of its own here, so it takes no width
            Overlay::Tab(Tab::Mine) => return Some(self.review_list(0.0, window, cx)),
            Overlay::Tab(tab) => self.tabs.lines(tab),
            Overlay::None | Overlay::Composer => return None,
        };
        if self.layers.overlay == Overlay::Tab(Tab::Prs) {
            return Some(reviews_host::reviews_area(self, window, cx));
        }
        if self.layers.overlay == Overlay::Tab(Tab::Checks) {
            return Some(self.checks_area(cx));
        }
        if self.layers.overlay != Overlay::Tab(Tab::Work) {
            return Some(lines_view::lines(&rows, &self.launched.theme).into_any_element());
        }
        Some(work_host::area(self, detail_width, cx))
    }

    fn orchestrator_area(&mut self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let id = Terminals::orchestrator_id();
        let covered = self.root_covered();
        let keyboard = covered
            || self
                .panes
                .terminals
                .focus_handle(&id, cx)
                .is_some_and(|handle| handle.contains_focused(window, cx));
        let shown = self.thread_shown();
        let content = if covered {
            self.panes.terminals.hide_all();
            if proposals_side::on_root(self) {
                proposals_side::area(self, cx)
            } else {
                requests_side::area(self, cx)
            }
        } else if shown {
            self.panes.terminals.hide_all();
            let thread = self.thread.render(&self.launched.theme, &cx.weak_entity());
            let rows = self.root_composer().lines();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(thread))
                .child(
                    lines_view::flowed(&rows, &self.launched.theme)
                        .debug_selector(|| "orchestrator-prompt".to_owned()),
                )
                .into_any_element()
        } else {
            match self.panes.terminals.view(&id) {
                Ok(view) => view,
                Err(message) => {
                    lines_view::fault(&message);
                    self.unavailable("Terminal unavailable")
                }
            }
        };
        let switch =
            (self.chat.enabled && self.thread.has_thread()).then(|| self.thread_switch(shown, cx));

        let button = more_host::picker_button(self, ORCHESTRATOR, cx);
        let panel = more_host::picker_panel(self, ORCHESTRATOR, cx);

        let picker = button.map(|button| {
            div()
                .relative()
                .flex()
                .flex_col()
                .items_end()
                .child(button)
                .children(panel)
                .into_any_element()
        });

        let waiting = requests_side::header_buttons(self, cx);
        let tools = div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .children(waiting)
            .children(switch)
            .children(picker)
            .into_any_element();
        orchestrator::screen(
            &self.launched.theme,
            content,
            keyboard,
            &self.thread.facts,
            Some(tools),
        )
    }

    fn settings_of(&self, ws: &str) -> Option<&AgentSettings> {
        if ws == ORCHESTRATOR {
            self.thread.facts.settings()
        } else {
            self.heading.settings(ws)
        }
    }

    /// Between the thread and the terminal, in the pane's header.
    fn thread_switch(&self, shown: bool, cx: &Context<'_, Self>) -> Button {
        let label = if shown { "Terminal" } else { "Thread" };
        Button::new("orchestrator-switch", label, &self.launched.theme)
            .variant(Variant::Ghost)
            .in_bar()
            .on_press(
                ORCHESTRATOR_SWITCH,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.switch_thread(shown, window, cx);
                }),
            )
    }

    fn vacant_area(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let empty = self.controller.workspaces().cards().is_empty();
        match workspace_list::shown(&self.link.list, empty, self.controller.restore())? {
            Shown::Loading => Some(empty_state::loading(&self.launched.theme).into_any_element()),
            Shown::Restoring(restore) => {
                Some(empty_state::restoring(&self.launched.theme, restore).into_any_element())
            }
            Shown::NoWorkspaces => {
                let open = Button::new("open-work-list", "Open Work", &self.launched.theme)
                    .on_press(
                        EMPTY_OPEN_WORK,
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.toggle_tab(Tab::Work, window, cx);
                        }),
                    );
                let ask = Button::new(
                    "ask-orchestrator",
                    "Ask the orchestrator",
                    &self.launched.theme,
                )
                .disabled(self.link.down())
                .on_press(
                    EMPTY_ASK_ORCHESTRATOR,
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_tab(Tab::Orchestrator, window, cx);
                    }),
                );
                let items = self.controller.suggested();
                let pressed = |item: &WorkRow, row: Div| self.suggestion_row(item, row, cx);
                let start = self.start_button(cx);
                let ask = div()
                    .debug_selector(|| "ask-orchestrator".to_owned())
                    .child(ask);
                let buttons = start
                    .into_iter()
                    .chain([open.into_any_element(), ask.into_any_element()]);
                Some(
                    empty_state::no_workspaces(
                        &self.launched.theme,
                        items,
                        &pressed,
                        buttons.collect(),
                    )
                    .into_any_element(),
                )
            }
            Shown::Failed(_) => None,
        }
    }

    /// A click starts it.
    fn suggestion_row(&self, item: &WorkRow, row: Div, cx: &Context<'_, Self>) -> AnyElement {
        let call = start_call(&item.repo, &item.id);

        row.id(SharedString::from(format!(
            "suggested-{}-{}",
            item.repo, item.id
        )))
        .clickable(&self.launched.theme)
        .on_press(
            EMPTY_SUGGESTION,
            cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.carry_out(Outcome::Act(call.clone()), window, cx);
                cx.notify();
            }),
        )
        .into_any_element()
    }

    /// None while there is nothing to suggest.
    fn start_button(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let item = self.controller.suggested().first()?;
        let label = format!("Start an agent on {}", empty_state::item_name(&item.id));
        let call = start_call(&item.repo, &item.id);
        let button = Button::new("start-suggested", label, &self.launched.theme)
            .variant(Variant::Primary)
            .disabled(self.link.down())
            .on_press(
                EMPTY_START_SUGGESTED,
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.carry_out(Outcome::Act(call.clone()), window, cx);
                    cx.notify();
                }),
            );

        Some(button.into_any_element())
    }

    /// Gives the keyboard back to the diff.
    fn pick_scope(
        &mut self,
        workspace: &str,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.switch_scope(workspace, scope, cx);
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.window.focus, cx);
        cx.notify();
    }

    fn pick_in_diff(
        &mut self,
        workspace: &str,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(pane) = self.diff.diffs.get(workspace) {
            pane.pick(pick);
        }
        // The wheel reads; only a click takes the keyboard.
        if matches!(pick, Pick::Wheel(_) | Pick::ColumnWheel(_)) {
            cx.notify();
            return;
        }
        self.run_diff_effects(workspace, cx);
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.window.focus, cx);
        cx.notify();
    }

    /// Hands the keyboard back to the shell.
    fn change_diff(
        &mut self,
        workspace: &str,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
        change: impl FnOnce(&mut DiffPane),
    ) {
        if let Some(pane) = self.diff.diffs.get(workspace) {
            change(pane);
        }
        window.focus(&self.window.focus, cx);
        cx.notify();
    }

    fn show_everything(
        &mut self,
        workspace: &str,
        everything: bool,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.change_diff(workspace, window, cx, |pane| {
            if pane.state().everything() != everything {
                pane.toggle_everything();
            }
        });
    }

    fn diff_area(&mut self, workspace: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let width = self.diff_width(workspace);
        let (header, body) = self.diff_parts(workspace, true, (width, Vec::new()), cx)?;
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(header)
                .child(div().flex_1().min_h(px(0.0)).child(body))
                .into_any_element(),
        )
    }

    /// The width of the side that draws the diff.
    fn diff_width(&self, workspace: &str) -> f32 {
        self.side_width(workspace, Content::Diff)
    }

    /// The width of the side that draws `content`.
    fn side_width(&self, workspace: &str, content: Content) -> f32 {
        if let Some(width) = popout_host::width(self, content) {
            return width;
        }
        let whole = self.header_row.width;
        let beside = self.placement(workspace) == Placement::Column
            && split_view::drawn_sides(self, workspace).len() > 1;
        match self.diff.column.sides.side_of(content) {
            Some(Side::Left) if beside => whole - self.diff.column.px,
            _ if beside => self.diff.column.px,
            _ => whole,
        }
    }

    fn full_diff_area(&mut self, window: &Window, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let workspace = self.full_diff()?.to_owned();

        if let Some(output) = output_side::area(self, &workspace, cx) {
            return Some(output);
        }

        let shell = cx.weak_entity();
        let close = Button::new("diff-close", "Close", &self.launched.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_press(DIFF_CLOSE, move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.close_full_diff(window, cx);
                        cx.notify();
                    })
                    .unwrap_or_default();
            });
        let end = vec![
            (
                button_width(&workspace),
                div().child(workspace.clone()).into_any_element(),
            ),
            (button_width("Close"), close.into_any_element()),
        ];
        let width = f32::from(window.viewport_size().width);
        let (header, body) = self.diff_parts(&workspace, false, (width, end), cx)?;
        let on_pick = Self::diff_picker(&workspace, cx);
        let pane = self.diff.diffs.get(&workspace)?;
        let count = read_label(
            pane.state().files().len(),
            pane.hidden().0,
            pane.state().everything(),
        );
        let column = pane.file_column(&on_pick);
        Some(full_diff::frame(
            &self.launched.theme,
            header,
            full_diff::Column {
                width: diff_files(width),
                count,
                files: column,
            },
            body,
        ))
    }

    fn diff_picker(workspace: &str, cx: &Context<'_, Self>) -> OnPick {
        let picker = cx.weak_entity();
        let diff_of = workspace.to_owned();
        Rc::new(move |pick, window, cx| {
            picker
                .update(cx, |shell, cx| {
                    shell.pick_in_diff(&diff_of, pick, window, cx);
                })
                .unwrap_or_default();
        })
    }

    /// Shares a choice made in this pane, or gives it the shared ones.
    fn sync_diff_prefs(&mut self, workspace: &str, cx: &Context<'_, Self>) {
        let shared = self.diff.header.prefs;
        let Some(pane) = self.diff.diffs.get(workspace) else {
            return;
        };
        let followed = pane.following();
        let chosen = pane.sync_prefs(shared);
        // A restored or shared follow choice has no key press to start the reload loop.
        let follow_changed = pane.following() != followed;
        if let Some(chosen) = chosen {
            self.diff.header.prefs = chosen;
            self.save_layout(cx);
        }
        if follow_changed {
            self.set_follow(workspace, cx);
        }
    }

    fn diff_parts(
        &mut self,
        workspace: &str,
        narrow: bool,
        (width, end): (f32, Vec<(f32, AnyElement)>),
        cx: &Context<'_, Self>,
    ) -> Option<(Div, AnyElement)> {
        let chosen = self.picked_layout();
        self.sync_diff_prefs(workspace, cx);
        let on_pick = Self::diff_picker(workspace, cx);
        let pane = self.diff.diffs.get(workspace)?;
        pane.fit_mode(narrow, chosen);
        let selected = SCOPES
            .iter()
            .position(|listed| *listed == pane.scope())
            // a commit range is none of the choices
            .unwrap_or_else(|| {
                if pane.scope() == Scope::Commits {
                    SCOPES.len()
                } else {
                    0
                }
            });
        let keep_hint = pane.refused().is_some();
        let hint = pane.refused().or_else(|| pane.note());
        let hint = hint.map(str::to_owned);
        let mut labels = SCOPES.map(|scope| scope_label(scope).to_owned());
        let pinned = pane.turn().filter(|turn| !turn.latest);
        if let (Some(turn), Some(last)) = (pinned, labels.last_mut()) {
            *last = format!("Turn {}", turn.clock);
        }
        let body = pane.view_picking(&on_pick);
        let scopes = Self::scope_entries(workspace, &labels, selected, cx);
        let pane = self.diff.diffs.get(workspace)?;
        let named = labels
            .get(selected)
            .filter(|_| pane.scope() != Scope::Branch)
            .map(|label| Self::scope_name(&self.launched.theme, label));
        let end = named.into_iter().chain(end).collect();
        let menu = diff_header::menu_entries(pane, &on_pick, scopes);
        let controls =
            diff_header::view_controls("diff-layout", pane, &self.launched.theme, &on_pick);
        let header = ViewHeader {
            controls,
            menu,
            hint,
            keep_hint,
            end,
        }
        .draw(&self.launched.theme, width, |entries| {
            header_row::more(self, workspace, entries, cx)
        });
        Some((header, body))
    }

    fn scope_entries(
        workspace: &str,
        labels: &[String; 3],
        selected: usize,
        cx: &Context<'_, Self>,
    ) -> Vec<Entry> {
        labels
            .iter()
            .zip(SCOPES)
            .zip(SCOPE_CONTROLS)
            .enumerate()
            .map(|(index, ((label, scope), control))| {
                let shell = cx.weak_entity();
                let name = workspace.to_owned();
                let item = Item::new(label.clone())
                    .checked(index == selected)
                    .on_press(control, move |window, cx| {
                        shell
                            .update(cx, |shell, cx| shell.pick_scope(&name, scope, window, cx))
                            .unwrap_or_default();
                    });
                Entry::Item(item)
            })
            .collect()
    }

    /// The bar's word for a scope other than the default, with its width.
    fn scope_name(theme: &Theme, label: &str) -> (f32, AnyElement) {
        let name = div()
            .debug_selector(|| "diff-scope".to_owned())
            .text_color(rgb(theme.color(Token::Ink).hex()))
            .child(label.to_owned());
        (button_width(label), name.into_any_element())
    }

    fn pane_area(
        &mut self,
        window: &Window,
        sizes: Layout,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        self.overlay_area(window, sizes.detail, cx)
            .or_else(|| self.main_area(cx))
    }

    fn press_request(&mut self, name: &str, cx: &mut Context<'_, Self>) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        self.requests_key(&key, None, cx);
        cx.notify();
    }

    fn main_area(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return self.vacant_area(cx);
        };
        if self.layers.overlay == Overlay::Composer
            && let Some(host) = self.composers.get_mut(&workspace)
        {
            let rows = host.lines();
            return Some(lines_view::lines(&rows, &self.launched.theme).into_any_element());
        }
        if let Some((side, _)) = view_mode_host::on(self, &workspace) {
            return Some(split_view::side_pane(self, &workspace, side, cx));
        }
        if let Some(picked) = content_host::single(self, &workspace, cx) {
            return Some(picked);
        }
        let placement = self.placement(&workspace);
        let Some(_) = split_view::split_sides(self).filter(|_| placement != Placement::Full) else {
            let content = if split_view::turns_drawn(self) {
                self.turns_content(&workspace, cx)
            } else {
                self.tab_content(&workspace, cx)
            };
            return Some(self.framed_pane(&workspace, None, content, cx));
        };
        if self.right_only(&workspace) {
            let rail = self.side_rail(Side::Left, cx);
            let pane = split_view::side_pane(self, &workspace, Side::Right, cx);
            return Some(
                div()
                    .size_full()
                    .flex()
                    .child(rail)
                    .child(div().flex_1().min_w_0().child(pane))
                    .into_any_element(),
            );
        }
        let pane = split_view::side_pane(self, &workspace, Side::Left, cx);
        if placement != Placement::Column {
            let right_hidden = self.layers.overlay == Overlay::None
                && !self.diff.column.split.shows.includes(Side::Right);
            if !right_hidden {
                return Some(pane);
            }
            let rail = self.side_rail(Side::Right, cx);
            return Some(
                div()
                    .size_full()
                    .flex()
                    .child(div().flex_1().min_w_0().child(pane))
                    .child(rail)
                    .into_any_element(),
            );
        }
        let column = split_view::side_pane(self, &workspace, Side::Right, cx);
        Some(self.split_with(pane, column, cx))
    }

    /// `column` takes the diff's width at the right of `pane`, with the divider between them.
    fn split_with(
        &self,
        pane: AnyElement,
        column: AnyElement,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let column = div()
            .w(px(self.diff.column.px))
            .flex_none()
            .min_h_0()
            .border_l_1()
            .border_color(rgb(self.launched.theme.color(Token::Line).hex()))
            .child(column);
        let handle = self.split_handle(cx);
        div()
            .id("split")
            .size_full()
            .flex()
            .relative()
            .on_drag_move(
                cx.listener(|shell, moved: &DragMoveEvent<SplitDrag>, _, cx| {
                    let right = f32::from(moved.bounds.right());
                    let pointer = f32::from(moved.event.position.x);
                    let main = f32::from(moved.bounds.size.width);
                    shell.diff.column.split = Split::dragged(right - pointer, main);
                    shell.diff.column.dragging = true;
                    cx.notify();
                }),
            )
            .child(div().flex_1().min_w_0().child(pane))
            .child(column)
            .child(handle)
            .into_any_element()
    }

    /// A button of a split header or rail that puts `shows` on screen.
    fn sides_button(
        &self,
        id: &'static str,
        (icon, name): (Lucide, &'static str),
        shows: Shows,
        cx: &Context<'_, Self>,
    ) -> impl IntoElement + use<> {
        let shell = cx.entity().downgrade();

        div().debug_selector(move || id.to_owned()).child(
            IconButton::new(id, icon, name, &self.launched.theme).on_press(
                shows.control(),
                move |_, window, cx| {
                    let _gone = shell.update(cx, |shell, cx| {
                        shell.show_sides(shows, window, cx);
                        cx.notify();
                    });
                },
            ),
        )
    }

    /// What a side's header offers: maximize and hide, or restore while the other is hidden.
    fn side_buttons(&self, side: Side, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        if self.diff.column.split.shows == Shows::only(side) {
            let restore = (Lucide::Minimize2, "Restore the split");
            return vec![
                self.sides_button("split-restore", restore, Shows::Both, cx)
                    .into_any_element(),
            ];
        }
        let (max_id, hide_id, max, hide, other) = match side {
            Side::Left => (
                "left-maximize",
                "left-hide",
                "Maximize the left side",
                (Lucide::PanelLeftClose, "Hide the left side"),
                Side::Right,
            ),
            Side::Right => (
                "right-maximize",
                "right-hide",
                "Maximize the right side",
                (Lucide::PanelRightClose, "Hide the right side"),
                Side::Left,
            ),
        };

        vec![
            self.sides_button(max_id, (Lucide::Maximize2, max), Shows::only(side), cx)
                .into_any_element(),
            self.sides_button(hide_id, hide, Shows::only(other), cx)
                .into_any_element(),
        ]
    }

    /// Stands where the hidden `side` was.
    fn side_rail(&self, side: Side, cx: &Context<'_, Self>) -> AnyElement {
        let (id, show) = match side {
            Side::Left => ("left-show", (Lucide::PanelLeftOpen, "Show the left side")),
            Side::Right => (
                "right-show",
                (Lucide::PanelRightOpen, "Show the right side"),
            ),
        };
        let line = rgb(self.launched.theme.color(Token::Line).hex());

        div()
            .w(px(f32::from(size::SPLIT_RAIL)))
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pt(px(f32::from(space::S8)))
            .border_color(line)
            .map(|rail| match side {
                Side::Left => rail.border_r_1(),
                Side::Right => rail.border_l_1(),
            })
            .child(self.sides_button(id, show, Shows::Both, cx))
            .into_any_element()
    }
    fn split_handle(&self, cx: &Context<'_, Self>) -> impl IntoElement + use<> {
        self.divider(self.diff.column.px)
            .on_drag(SplitDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(cx.listener(|shell, click: &ClickEvent, window, cx| {
                if click.click_count() == 2 {
                    click_log::record(SPLIT_RESET, window, cx);
                    shell.diff.column.split = Split::default();
                    shell.save_layout(cx);
                    cx.notify();
                }
            }))
    }

    /// Lies over the column's inner border, so it takes no room. A line shows while it is dragged.
    fn divider(&self, width: f32) -> Stateful<Div> {
        let half = f32::from(size::SPLIT_HANDLE) / 2.0;
        let thick = px(f32::from(size::SPLIT_HANDLE));
        let line = div()
            .absolute()
            .bg(rgb(self.launched.theme.color(Token::Focus).hex()))
            .left(px(half - 1.0))
            .h_full()
            .w(px(2.0));

        div()
            .id("split-handle")
            .debug_selector(|| "split-handle".to_owned())
            .absolute()
            .occlude()
            .top_0()
            .bottom_0()
            .right(px(width - half))
            .w(thick)
            .cursor_col_resize()
            .children(self.diff.column.dragging.then_some(line))
    }

    fn fit_split(
        &mut self,
        sizes: Layout,
        width: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.settle_split(cx);
        let narrow = self.diff.column.width() == Width::Narrow;
        let mut split = self.diff.column.split;
        let covered = self.layers.overlay != Overlay::None && split.shows == Shows::Right;
        if covered {
            split.shows = Shows::Both;
        }
        let fitted = sizes.with_split(split, width);
        self.diff.column.fit(fitted.diff);
        self.diff
            .column
            .room(fitted.agent_roomy(split.shows, width));
        if narrow {
            split_view::host_running_editor(self, cx);
        }
        self.take_hidden_keys(window, cx);
        self.attach_visible_terminal(cx);
        content_host::follow(self, cx);
    }

    /// The divider can leave the window mid-drag, so the release is read from the drag itself.
    fn settle_split(&mut self, cx: &Context<'_, Self>) {
        if !cx.has_active_drag() {
            self.diff.column.dragging = false;
        }
        if !cx.has_active_drag() && self.tabs.armada().settle_resize() {
            self.save_layout(cx);
        }
        if self.diff.column.unsaved() {
            self.save_layout(cx);
        }
    }

    /// Every diff pane is fitted to it from the next draw.
    fn keep_layout(&mut self, mode: Mode, cx: &Context<'_, Self>) {
        self.diff.column.diff_layout = Some(mode.into());
        self.save_layout(cx);
    }

    /// The picked layout of the diffs; none while their width picks it.
    fn picked_layout(&self) -> Option<Mode> {
        self.diff.column.diff_layout.map(DiffLayout::mode)
    }

    /// A stub window never writes the real layout. Each save waits for the one before it, so the newest wins.
    fn save_layout(&mut self, cx: &Context<'_, Self>) {
        if self.reach.stub.is_some() {
            return;
        }
        let saved = Saved {
            split: self.diff.column.split,
            sides: popout_host::saved_sides(self),
            single: self.diff.column.single,
            diff: self.diff.column.diff_layout,
            view: self.diff.header.prefs,
            page: self.browser.size,
            armada: self.tabs.armada_shown().panels(),
            sdk: self.sdk.chosen().clone(),
        };
        let root = self.launched.root.clone();
        let previous = self.diff.column.saving.take();
        self.diff.column.saving = Some(cx.background_executor().spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            layout_file::save(&root, &saved);
        }));
    }

    fn unavailable(&self, what: &'static str) -> AnyElement {
        div()
            .p(px(PAD))
            .text_color(rgb(self.launched.theme.color(Token::InkMuted).hex()))
            .child(what)
            .into_any_element()
    }

    fn diff_content(&mut self, workspace: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if let Some(panel) = panel_glue::panel_area(self, workspace, cx) {
            return Some(panel);
        }
        if self
            .diff
            .error
            .as_ref()
            .is_some_and(|(ws, _)| ws == workspace)
        {
            return Some(self.unavailable("Diff unavailable"));
        }
        let unread = |pane: &mut DiffPane| pane.state().files().is_empty();
        if self.opening(workspace) && self.diff.diffs.get(workspace).is_none_or(unread) {
            return Some(self.unavailable("Loading diff"));
        }
        self.diff_area(workspace, cx)
    }

    fn tab_content(&mut self, workspace: &str, cx: &Context<'_, Self>) -> AnyElement {
        if self.placement(workspace) == Placement::Full
            && let Some(area) = pending_side::area(self, workspace, cx)
                .or_else(|| output_side::area(self, workspace, cx))
                .or_else(|| self.diff_content(workspace, cx))
        {
            return area;
        }
        let id = self
            .panes
            .top_editor(workspace)
            .cloned()
            .unwrap_or_else(|| session_id(workspace, self.kind_of(workspace)));
        if id == session_id(workspace, PaneKind::Claude)
            && let Some(area) = sdk_view::area(self, workspace, cx)
        {
            return area;
        }
        match self.panes.terminals.view(&id) {
            Ok(view) => view,
            Err(message) => {
                lines_view::fault(&format!("{workspace}: {message}"));
                self.no_terminal(workspace, &id, cx)
            }
        }
    }

    /// An agent pane with a server to ask offers to start its agent.
    fn no_terminal(&self, ws: &str, id: &str, cx: &Context<'_, Self>) -> AnyElement {
        if self.reach.daemon.is_some() && id == session_id(ws, PaneKind::Claude) {
            agent_start::empty_pane(&self.panes.starts, &self.launched.theme, ws, cx)
        } else {
            self.unavailable("Terminal unavailable")
        }
    }

    /// True when one matched.
    fn on_pane_chord(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if let Some(screen) = screens::of_key(&event.keystroke) {
            self.show_screen(screen, window, cx);
        } else if is_leave(event) {
            self.focus_top(false);
            self.focus_turns(false);
            self.diff.column.blur();
            window.focus(&self.window.focus, cx);
        } else if is_toggle_top(event) {
            self.toggle_top(window, cx);
        } else if let Some(overlay) = overlay_chord(event) {
            self.toggle_overlay(overlay, window, cx);
        } else if is_toggle_turns(event) {
            self.toggle_turns(window, cx);
        } else if is_toggle_perf(event) {
            self.toggle_tab(Tab::Perf, window, cx);
        } else if is_settings(event) {
            settings_host::toggle(self, window, cx);
        } else if settings_host::open(self) && is_save(event) {
            settings_host::save(self, window, cx);
        } else if welcome_host::takes_enter(self, event, window) {
            welcome_host::act(self, crate::welcome_view::Act::Next, window, cx);
        } else {
            return self.on_view_chord(event, window, cx);
        }
        true
    }

    /// Diff, shell, editor and resume chords; true when one matched.
    fn on_view_chord(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if is_full_diff(event) {
            self.toggle_full_diff(window, cx);
        } else if is_toggle_diff(event) {
            self.toggle_diff(window, cx);
        } else if is_toggle_agent(event) {
            self.toggle_agent(window, cx);
        } else if is_zoom_side(event) {
            self.zoom_side(window, cx);
        } else if is_toggle_shell(event) {
            self.shell_chord(window, cx);
        } else if is_open_editor(event) {
            self.open_editor(window, cx);
        } else if is_resume(event) {
            self.resume_in_shell(window, cx);
        } else if is_toggle_artifacts(event) {
            artifacts_host::chord(self, window, cx);
        } else {
            return content_host::on_chord(self, event, window, cx);
        }
        true
    }

    /// True when one matched.
    fn on_tab_chord(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if is_next_needed(event) {
            self.open_next_needed(window, cx);
            return true;
        }
        if is_next_waiting(event) {
            self.controller.open_next_waiting();
        } else if is_close_tab(event) {
            let closed = self.controller.workspaces().focused().map(str::to_owned);
            self.controller.close_tab();
            self.keep_picked(closed.as_deref());
        } else if let Some(tab) = tab_move(plain_alt(event), &event.keystroke.key) {
            match tab {
                TabMove::Cycle(forward) => self.controller.cycle_tab(forward),
                TabMove::Step(forward) => self.controller.step_workspace(forward),
                TabMove::Goto(index) => self.controller.goto_workspace(index),
            }
        } else {
            return false;
        }
        self.show_focused_tab(window, cx);
        true
    }

    fn show_focused_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.leave_orchestrator();
        self.sync_top(cx);
        if self.diff_workspace().is_some() {
            window.focus(&self.window.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn ask_removal(&mut self, ws: String, window: &Window, cx: &Context<'_, Self>) {
        let Some(daemon) = self.reach.daemon.clone() else {
            self.report(format!("No server: cannot read local work in {ws}"));
            return;
        };
        if self.removals.leaving.contains_key(&ws) {
            self.reports.notice = Some(format!("{ws} is already being removed"));
            return;
        }
        if self.removals.reading.is_some() {
            return;
        }
        self.removals.reading = Some(ws.clone());
        cx.spawn_in(window, async move |this, cx| {
            let read = local_task(daemon, ws.clone(), cx).await;
            this.update_in(cx, |shell, window, cx| {
                shell.removals.reading = None;
                match read {
                    Ok(work) => shell.show_removal(&ws, &work, window, cx),
                    Err(message) => shell.report(message),
                }
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn show_removal(
        &self,
        ws: &str,
        work: &LocalWork,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let face = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .map_or_default(|card| card.face.clone());
        let name = face
            .item
            .as_deref()
            .map_or_else(|| ws.to_owned(), empty_state::item_name);
        let removal = removal::removal(&name, face.title.as_deref(), work);
        let answer = |call: ActionCall| {
            let (shell, ws) = (cx.entity().downgrade(), ws.to_owned());
            move |_: &mut Window, cx: &mut App| {
                let _gone = shell.update(cx, |shell, cx| shell.send_removal(&ws, &call, cx));
            }
        };
        let mut dialog = removal_view::dialog(&removal, &self.launched.theme)
            .on_press(WORKSPACE_REMOVE, answer(removal.confirm.call.clone()));
        if let Some(lose) = removal.lose {
            dialog = dialog.other(lose.label, WORKSPACE_REMOVE_OTHER, answer(lose.call));
        }
        dialog.open(&self.launched.theme, window, cx);
    }

    fn send_removal(&mut self, ws: &str, call: &ActionCall, cx: &mut Context<'_, Self>) {
        let pending = match self.reach.actions.prepare(call) {
            Ok(pending) => pending.within(REMOVAL_LIMIT),
            Err(message) => {
                self.report(message);
                cx.notify();
                return;
            }
        };
        let before = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .and_then(|card| card.face.remove_error.clone());
        if self.removals.leaving.contains_key(ws) {
            return;
        }
        self.removals.leaving.insert(ws.to_owned(), before);
        let ws = ws.to_owned();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let sent = cx
                .background_executor()
                .spawn(async move { pending.send() })
                .await;
            this.update(cx, |shell, cx| shell.removal_sent(&ws, sent, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    /// An accepted removal stays marked until its card goes.
    fn removal_sent(&mut self, ws: &str, sent: Result<(), String>, cx: &mut Context<'_, Self>) {
        if let Err(message) = sent {
            self.removals.leaving.remove(ws);
            self.report(message);
        }
        cx.notify();
    }
    /// The repos the focused workspace holds.
    fn focused_repos(&self) -> Vec<String> {
        let workspaces = self.controller.workspaces();
        let focused = workspaces.focused();

        workspaces
            .cards()
            .iter()
            .filter(|card| Some(card.ws.as_str()) == focused)
            .flat_map(|card| &card.claims)
            .map(|claim| claim.repo.clone())
            .collect()
    }

    fn carry_out(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<'_, Self>) {
        match outcome {
            Outcome::Idle | Outcome::Opened | Outcome::Tab(_) => {}
            Outcome::Quit => cx.quit(),
            Outcome::Browser => browser_host::toggle(self, window, cx),
            Outcome::Press(button) => self.press_button(&button, cx),
            Outcome::Act(call) => {
                if let Err(message) = self.reach.actions.post(&call) {
                    self.report(message);
                }
            }
            Outcome::Remove(ws) => self.ask_removal(ws, window, cx),
            Outcome::StartItem => {
                act_dialogs::start_item(self, self.focused_repos(), window, cx);
            }
            Outcome::Notice(message) => self.reports.notice = Some(message),
            Outcome::Link(url) => cx.open_url(&url),
            Outcome::Editor(ws) => self.edit_workspace(&ws, window, cx),
            Outcome::PullRequest(ws) => self.open_pull_request(&ws, cx),
            Outcome::More => more_host::open_more(self, window, cx),
            Outcome::Search if self.controller.screen() == Screen::Finished => {
                self.finished.focus(window, cx);
            }
            Outcome::Search => self.search.focus(window, cx),
            Outcome::Menu(what) => {
                if let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) {
                    more_host::more_action(self, &ws, &what, window, cx);
                }
            }
            Outcome::Header(action) => header_host::header_action(self, action, cx),
            Outcome::Diff => self.leader_diff(window, cx),
            Outcome::Shell => self.leader_shell(window, cx),
            Outcome::TopKey { ws, key } => self.top_key(ws, key, window, cx),
        }
    }

    fn agent_pane_hidden(&self) -> bool {
        self.layers.overlay.covers() || self.layers.cover != Cover::None
    }

    fn leader_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let editing = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|workspace| self.diff.over.back.contains_key(workspace));
        if self.full_diff().is_some() {
            self.close_full_diff(window, cx);
            return;
        }
        if self.agent_pane_hidden() || editing {
            self.reports.notice = Some(format!("Leader {DIFF_KEY}: no agent pane is showing"));
            return;
        }
        self.toggle_diff(window, cx);
    }

    fn leader_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.agent_pane_hidden() {
            self.reports.notice = Some(format!("Leader {SHELL_KEY}: no agent pane is showing"));
            return;
        }
        self.diff.over.full = None;
        self.shell_chord(window, cx);
    }

    fn top_key(
        &mut self,
        ws: String,
        key: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.reach.daemon.clone().filter(|daemon| !daemon.is_down()) else {
            let pressed = top_keys::resolve(Err(DOWN.to_owned()), &key);
            self.top_key_read(&ws, pressed, window, cx);
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let asked = ws.clone();
            let pressed = cx
                .background_executor()
                .spawn(async move {
                    let menu = more_menu::read(&daemon.within(MENU_READ), &asked);
                    top_keys::resolve(menu, &key)
                })
                .await;
            this.update_in(cx, |shell, window, cx| {
                shell.top_key_read(&ws, pressed, window, cx);
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn top_key_read(
        &mut self,
        ws: &str,
        pressed: Pressed,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match pressed {
            Pressed::Window(outcome) => {
                if self.controller.workspaces().focused() == Some(ws) {
                    self.carry_out(outcome, window, cx);
                }
            }
            Pressed::Open(url) => cx.open_url(&url),
            Pressed::App { call, told } => {
                self.reports.notice = Some(told);
                header_host::send_app(self, call, None, cx);
            }
            Pressed::Nothing(why) => self.reports.notice = Some(why),
        }
        cx.notify();
    }

    fn usage_sender(cx: &Context<'_, Self>) -> OnUsage {
        let shell = cx.weak_entity();

        Rc::new(move |input, _, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.usage_input(input, cx));
        })
    }

    fn usage_input(&mut self, input: UsageInput, cx: &mut Context<'_, Self>) {
        let input = match input {
            UsageInput::OverChips(over) => Input::Over(Hung::Usage, over),
            UsageInput::OverPanel(over) => Input::OverPanel(over),
            UsageInput::Press => Input::Press(Hung::Usage),
            UsageInput::Away => Input::PressedOutside,
        };
        if popover_glue::feed(self, input, cx) {
            cx.notify();
        }
    }

    fn shows_agent(&self, ws: &str) -> bool {
        let sides = split_view::split_sides(self);
        let claude = sides.and_then(|sides| sides.side_of(Content::Claude));
        let covered = split_view::editor_runs(self, ws)
            && claude.is_none_or(|side| Some(side) == sides.and_then(Sides::editor_host));
        self.placement(ws) != Placement::Full
            && sides.is_none_or(|sides| sides.shows(Content::Claude))
            && !covered
            && matches!(self.kind_of(ws), PaneKind::Claude)
    }

    fn header_buttons(&self, ws: &str, side: Side, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        let offered = self.layers.overlay == Overlay::None
            && self.splittable().as_deref() == Some(ws)
            && self.placement(ws) != Placement::Full
            && (side == Side::Right || self.diff.column.header == HeaderRoom::Roomy);

        let layout = if offered {
            self.side_buttons(side, cx)
        } else {
            Vec::new()
        };
        view_mode_host::buttons(self, side, cx)
            .into_iter()
            .chain(layout)
            .collect()
    }

    /// `slot` is the side and whether the keyboard is in it; None while the window shows one pane.
    fn framed_pane(
        &mut self,
        ws: &str,
        slot: Option<(Side, bool)>,
        content: AnyElement,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let (side, keyboard) = (
            slot.map(|(side, _)| side),
            slot.is_some_and(|(_, held)| held),
        );
        // One side holds the More menu and names the workspace.
        let anchor = side.is_none_or(|side| {
            side == self
                .diff
                .column
                .sides
                .side_of(Content::Claude)
                .unwrap_or(Side::Left)
        });
        let claude = side.is_none_or(|side| self.diff.column.sides.of(side) == Content::Claude);
        more_host::close_elsewhere(self, ws);
        let heading = if claude && self.shows_agent(ws) {
            let cards = self.controller.workspaces().cards();
            let card = cards.iter().find(|card| card.ws == ws);
            self.heading
                .of(
                    ws,
                    card.map_or(&[], |card| &card.claims),
                    card.map(|card| &card.face),
                    self.menus.popover.open() == Some(&Hung::Usage),
                )
                .element(
                    &self.launched.theme,
                    more_host::picker_button(self, ws, cx),
                    &Self::usage_sender(cx),
                )
        } else {
            div()
                .flex_1()
                .children(anchor.then(|| ws.to_owned()))
                .into_any_element()
        };
        let buttons = side.map_or_else(Vec::new, |side| self.header_buttons(ws, side, cx));
        let view = (claude && self.shows_agent(ws))
            .then(|| sdk_view::toggle(self, ws, cx))
            .flatten();
        let menus = anchor.then(|| more_host::menu_column(self, ws, cx));
        let header = div()
            .flex()
            .w_full()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .children(side.map(|side| split_view::side_picker(self, side, cx)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(heading),
            )
            .children(view)
            .children(buttons)
            .children(menus);

        PaneFrame::new(&self.launched.theme, header, content)
            .keyboard(keyboard)
            .into_any_element()
    }

    /// The shell first, as a tab with no terminal takes no focus of its own.
    fn leave_panel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        window.focus(&self.window.focus, cx);
        self.focus_pane(window, cx);
    }

    /// Taken before any pane so a focused terminal never sees them; true when the key was part of the chord.
    fn on_leader(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.layers.overlay.covers() {
            return false;
        }
        let key = key_of(&event.keystroke);
        let Some(outcome) = self.controller.leader_press(&key) else {
            return false;
        };
        self.reports.notice = None;
        self.carry_out(outcome, window, cx);

        true
    }

    fn panel_wants_escape(&self) -> bool {
        requests_side::wants_escape(self) || proposals_side::wants_escape(self)
    }

    /// Escape in any filter field; true when one took it.
    fn leave_filter(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        work_host::leave_work_filter(self, keystroke, window, cx)
            || work_host::leave_levels(self, keystroke, window, cx)
            || self.leave_perf_filter(keystroke, window, cx)
            || list_search::search_key(self, keystroke, window, cx)
            || finished_glue::find_key(self, keystroke, window, cx)
            || finished_diff_host::key(self, keystroke, window, cx)
            || settings_host::leave_find(self, keystroke, window, cx)
    }

    fn click_top(&mut self, click: Click, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(top) = self.tops.shown.as_mut() {
            top.host.click(click);
        }
        // The clicked control holds the focus, where the shell hears no key.
        if self.tops.focused {
            window.focus(&self.window.focus, cx);
        } else {
            self.leave_panel(window, cx);
        }
        cx.notify();
    }

    fn perf_filter_field(window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Filter rows"));
        cx.subscribe_in(&field, window, |shell, field, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                let text = field.read(cx).value();
                shell.tabs.perf().set_filter(&text);
                cx.notify();
            }
        })
        .detach();

        field
    }

    /// Escape clears the Perf filter and Enter keeps it; both give the keys back.
    fn leave_perf_filter(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let typing = self.layers.overlay == Overlay::Tab(Tab::Perf)
            && self
                .frames
                .perf_widgets
                .filter
                .focus_handle(cx)
                .is_focused(window);
        if !typing || !matches!(keystroke.key.as_str(), "escape" | "enter") {
            return false;
        }
        if keystroke.key == "escape" {
            self.tabs.perf().set_filter("");
            self.sync_perf_filter(window, cx);
        }
        window.focus(&self.window.focus, cx);
        cx.notify();

        true
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.leave_filter(&event.keystroke, window, cx) {
            return;
        }
        if output_side::key(
            self,
            &key_of(&event.keystroke),
            &event.keystroke,
            window,
            cx,
        ) {
            return;
        }
        if !self.window.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let key = key_of(keystroke);
        if self.write_question(&key, keystroke.key_char.as_deref(), cx) {
            cx.notify();
            return;
        }
        if self.write_comment(&key, keystroke.key_char.as_deref()) {
            reviews_host::ask_thread_write(self, window, cx);
            cx.notify();
            return;
        }
        if self.side_comment_key(&key, keystroke.key_char.as_deref(), window, cx) {
            cx.notify();
            return;
        }
        if self.takes_early(event, &key, cx) || view_mode_host::key(self, &key, window, cx) {
            return;
        }
        if self.layers.cover == Cover::Gallery && key.name == "escape" {
            self.layers.cover = Cover::None;
            cx.notify();
            return;
        }
        if requests_side::key(self, &key, keystroke.key_char.as_deref(), window, cx)
            || proposals_side::key(self, &key, keystroke.key_char.as_deref(), window, cx)
            || self.thread_key(&key, keystroke, window, cx)
        {
            return;
        }
        if self.root_prompted() && self.root_key(&key, keystroke.key_char.as_deref(), window, cx) {
            cx.notify();
            return;
        }
        if panel_glue::panel_key(self, &key, cx) {
            cx.notify();
            return;
        }
        if let Some(workspace) = self.full_diff().map(str::to_owned) {
            self.full_diff_key(&workspace, &key, window, cx);
            cx.notify();
            return;
        }
        if self.layers.overlay == Overlay::Composer
            && self.composer_key(&key, keystroke.key_char.as_deref(), cx)
        {
            cx.notify();
            return;
        }
        if self.layers.overlay == Overlay::Review
            && reviews_host::review_key(self, &key, keystroke.key_char.as_deref(), window, cx)
        {
            cx.notify();
            return;
        }
        if let Some(tab) = self.open_tab()
            && self.tab_key(tab, keystroke, window, cx)
        {
            cx.notify();
            return;
        }
        if findings_glue::key(self, &key, window, cx) || self.route_to_turns(&key, window, cx) {
            cx.notify();
            return;
        }
        if self.route_to_top(&key) {
            cx.notify();
            return;
        }
        if self.column_diff_key(&key, window, cx) {
            cx.notify();
            return;
        }
        self.press_list(&key, window, cx);
    }

    /// A key for the comments on what a side shows: the artifacts first, unless the browser is engaged.
    fn side_comment_key(
        &mut self,
        key: &Key,
        typed: Option<&str>,
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> bool {
        (browser_host::comments_view::engaged(self)
            && browser_host::comments_view::key(self, key, typed, window, cx))
            || artifacts_host::comments_view::key(self, key, typed, cx)
            || browser_host::comments_view::key(self, key, typed, window, cx)
    }

    /// The keys taken before any surface: help, and a repeat that would give a merge its own confirming press.
    fn takes_early(&mut self, event: &KeyDownEvent, key: &Key, cx: &mut Context<'_, Self>) -> bool {
        if self.typing() {
            return false;
        }
        if is_help(&event.keystroke) {
            self.show_shortcuts();
            self.layers.shortcuts_by_key = true;
            cx.notify();
            return true;
        }
        event.is_held && matches!(key.name.as_str(), "m" | "a")
    }

    fn column_diff_key(
        &mut self,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(workspace) = self.diff_workspace() else {
            return false;
        };
        if self.open_tab().is_some() {
            return false;
        }
        // a key meant for the diff reaches neither the pane in its place nor the workspace list
        if pending_side::covering(self, &workspace).is_some() {
            let chorded = [Modifiers::CTRL, Modifiers::ALT, Modifiers::SUPER];
            return !chorded.iter().any(|&held| key.modifiers.contains(held));
        }
        let outcome = self.diff_key(&workspace, key, cx);
        if outcome == DiffKey::Ignored {
            return false;
        }
        if outcome == DiffKey::ToggleFull {
            self.toggle_full_diff(window, cx);
        }
        self.edit_from_diff(window, cx);
        true
    }

    /// Gives `key` to the workspace list, and the keyboard to the tab it opens.
    fn press_list(&mut self, key: &Key, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.reports.notice = None;
        if self.layers.overlay == Overlay::None
            && self.layers.cover == Cover::None
            && let Some(outcome) = self.controller.start_suggested(key, &self.link.list)
        {
            self.carry_out(outcome, window, cx);
            cx.notify();
            return;
        }
        self.controller
            .set_list_keyboard(self.list_has_keyboard(window));
        // a workspace key acts on the selected PR's workspace, never on one the list does not mark
        if self.open_tab() == Some(Tab::Prs) {
            let ws = self.tabs.prs().review_workspace().map(str::to_owned);
            let acts = Controller::acts_on_selected(key);
            let point = if acts {
                Controller::reveal_review
            } else {
                Controller::point_at
            };
            let marked = ws.is_some_and(|ws| point(&mut self.controller, &ws));
            if !marked && acts {
                cx.notify();
                return;
            }
        }
        let outcome = self.controller.press(key);
        let opened = outcome == Outcome::Opened;
        if let Outcome::Tab(name) = outcome {
            if let Some(tab) = Tab::from_name(&name).filter(|tab| self.open_tab() != Some(*tab)) {
                self.toggle_tab(tab, window, cx);
            }
        } else {
            self.carry_out(outcome, window, cx);
        }
        self.follow_cursor();
        self.sync_top(cx);
        if opened {
            self.leave_orchestrator();
        }
        if opened
            && !self.tops.focused
            && !self.side_list_focused()
            && self.diff_workspace().is_none()
        {
            self.focus_tab(window, cx);
        }
        cx.notify();
    }

    /// Renders are counted for `hold` after `SETTLE`, then the counts print, the visit rounds run and the window quits.
    fn bench_timeline(hold: Duration, window: &Window, cx: &Context<'_, Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this
                .update(cx, |shell, _| shell.frames.stats.settle())
                .is_err()
            {
                return;
            }
            let before = Usage::now();
            cx.background_executor().timer(hold).await;
            let idle_cpu_ms = Usage::now().cpu_ms.saturating_sub(before.cpu_ms);
            if this
                .update(cx, |shell, _| shell.frames.stats.freeze())
                .is_err()
            {
                return;
            }
            cx.background_executor().timer(REPORT_GRACE).await;
            let Ok((rounds, listed)) = this.update(cx, |shell, _| shell.report_idle(idle_cpu_ms))
            else {
                return;
            };
            if Self::visit_rounds(&this, rounds, &listed, cx)
                .await
                .is_err()
                || Self::bench_scenario(&this, &listed, hold, cx)
                    .await
                    .is_err()
            {
                return;
            }
            this.update(cx, |_, cx| cx.quit()).unwrap_or_default();
        })
    }

    /// Prints the idle figures, then says what to visit.
    fn report_idle(&self, idle_cpu_ms: u64) -> (u32, Vec<String>) {
        writeln!(
            std::io::stderr(),
            "{}\nidle_cpu_ms={idle_cpu_ms}\nidle_anon_kib={}",
            self.frames.stats.report(),
            Usage::now().anon_kib
        )
        .unwrap_or_default();
        let listed = self.controller.workspaces().cards();

        (
            self.launched.options.visit_rounds,
            listed.iter().map(|card| card.ws.clone()).collect(),
        )
    }

    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn visit_rounds(
        this: &WeakEntity<Self>,
        rounds: u32,
        listed: &[String],
        cx: &mut AsyncWindowContext,
    ) -> Result<(), ()> {
        for round in 1..=rounds {
            Self::visit_round(this, round, listed, cx).await?;
        }

        Ok(())
    }

    /// Shows every workspace in turn and prints what that cost.
    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn visit_round(
        this: &WeakEntity<Self>,
        round: u32,
        listed: &[String],
        cx: &mut AsyncWindowContext,
    ) -> Result<(), ()> {
        let gone = |_| ();
        let (before, renders) = this
            .update(cx, |shell, _| (Usage::now(), shell.frames.stats.renders()))
            .map_err(gone)?;
        for ws in listed {
            this.update_in(cx, |shell, window, cx| shell.go_to(ws, window, cx))
                .map_err(gone)?;
            cx.background_executor().timer(VISIT_HOLD).await;
        }
        this.update(cx, |shell, _| {
            let usage = Usage::now();
            writeln!(
                std::io::stderr(),
                "visit_round={round} visits={} cpu_ms={} renders={} build_p95_us={} anon_kib={}",
                listed.len(),
                usage.cpu_ms.saturating_sub(before.cpu_ms),
                shell.frames.stats.renders().saturating_sub(renders),
                shell.frames.stats.p95_micros_since(renders),
                usage.anon_kib
            )
            .unwrap_or_default();
        })
        .map_err(gone)
    }

    /// The figures only the `bench` stub can give, since they need a session host and diffs with their text.
    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn bench_scenario(
        this: &WeakEntity<Self>,
        listed: &[String],
        hold: Duration,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), ()> {
        let bench = this
            .update(cx, |shell, _| {
                shell
                    .reach
                    .stub
                    .as_ref()
                    .is_some_and(|stub| stub.scenario() == Scenario::Bench)
            })
            .map_err(drop)?;
        if !bench {
            return Ok(());
        }
        this.update(cx, |shell, _| {
            shell.panes.terminals.keep_up_to(BENCH_TERMINALS);
        })
        .map_err(drop)?;
        Self::terminal_panes(this, listed, cx).await?;
        Self::focused_cursor(this, hold, cx).await?;
        Self::other_screens(this, cx).await
    }

    /// Opens a shell pane on one workspace after another, printing the memory as they add up.
    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn terminal_panes(
        this: &WeakEntity<Self>,
        listed: &[String],
        cx: &mut AsyncWindowContext,
    ) -> Result<(), ()> {
        for (opened, ws) in (1..).zip(listed.iter().take(BENCH_TERMINALS)) {
            this.update_in(cx, |shell, window, cx| {
                shell.go_to(ws, window, cx);
                shell.shell_chord(window, cx);
            })
            .map_err(drop)?;
            cx.background_executor().timer(SCREEN_HOLD).await;
            this.update(cx, |shell, _| {
                writeln!(
                    std::io::stderr(),
                    "terminals={opened} live={} anon_kib={}",
                    shell.panes.terminals.live(),
                    Usage::now().anon_kib
                )
                .unwrap_or_default();
            })
            .map_err(drop)?;
        }

        Ok(())
    }

    /// The window idle with the last terminal's cursor blinking.
    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn focused_cursor(
        this: &WeakEntity<Self>,
        hold: Duration,
        cx: &mut AsyncWindowContext,
    ) -> Result<(), ()> {
        let (before, renders) = this
            .update(cx, |shell, _| (Usage::now(), shell.frames.stats.renders()))
            .map_err(drop)?;
        cx.background_executor().timer(hold).await;
        this.update(cx, |shell, _| {
            writeln!(
                std::io::stderr(),
                "cursor_idle_renders={} cursor_idle_cpu_ms={}",
                shell.frames.stats.renders().saturating_sub(renders),
                Usage::now().cpu_ms.saturating_sub(before.cpu_ms)
            )
            .unwrap_or_default();
        })
        .map_err(drop)
    }

    #[expect(
        clippy::future_not_send,
        reason = "a window's context stays on its thread"
    )]
    async fn other_screens(this: &WeakEntity<Self>, cx: &mut AsyncWindowContext) -> Result<(), ()> {
        let measured = [
            Screen::Reviews,
            Screen::Running,
            Screen::Checks,
            Screen::Perf,
        ];
        for row in SCREENS.iter().filter(|row| measured.contains(&row.screen)) {
            let (before, renders) = this
                .update_in(cx, |shell, window, cx| {
                    let start = (Usage::now(), shell.frames.stats.renders());
                    shell.show_screen(row, window, cx);
                    start
                })
                .map_err(drop)?;
            cx.background_executor().timer(SCREEN_HOLD).await;
            this.update(cx, |shell, _| {
                let usage = Usage::now();
                writeln!(
                    std::io::stderr(),
                    "screen={} cpu_ms={} renders={} build_p95_us={} anon_kib={}",
                    row.label,
                    usage.cpu_ms.saturating_sub(before.cpu_ms),
                    shell.frames.stats.renders().saturating_sub(renders),
                    shell.frames.stats.p95_micros_since(renders),
                    usage.anon_kib
                )
                .unwrap_or_default();
            })
            .map_err(drop)?;
        }

        Ok(())
    }

    fn open_stub_screen(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let scenario = self
            .reach
            .stub
            .as_ref()
            .map(ob_gui_fixture::Server::scenario);
        if scenario == Some(Scenario::Screensaver) {
            screensaver_host::open(self, window, cx);
        }
        let screen = scenario.and_then(Scenario::opens).and_then(Tab::from_name);
        if let Some(tab) = screen {
            self.toggle_tab(tab, window, cx);
        }
    }

    fn prepare_frame(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.layers.dialog = if window.has_active_dialog(cx) {
            Dialog::Open
        } else {
            Dialog::Closed
        };
        more_host::drop_hidden_picker(self);
        if self.frames.reported
            && !self.list_has_keyboard(window)
            && !self.search.typing(window, cx)
        {
            self.controller.stop_peeking();
        }
        if !self.frames.reported {
            self.frames.reported = true;
            self.open_stub_screen(window, cx);
            welcome_host::first_run(self, window, cx);
            let started = self.frames.started;
            let options = self.launched.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
            window.focus(&self.window.focus, cx);
            cx.on_blur(&self.window.focus, window, |shell, _, cx| {
                shell.focus_turns(false);
                shell.diff.column.blur();
                cx.notify();
            })
            .detach();
            if let Some(seconds) = options.idle_seconds {
                self.frames.bench = Some(Self::bench_timeline(
                    Duration::from_secs(seconds),
                    window,
                    cx,
                ));
            }
        }
        self.close_finished_editor(window, cx);
        panel_glue::settle_panel_keyboard(self, window, cx);
        content_host::settle_keyboard(self, window, cx);
        // Many paths change the overlay, so the screen is read once a frame, before anything is sized.
        self.sync_top(cx);
        let title = self.controller.workspaces().title();
        if title != self.window.title {
            window.set_window_title(&title);
            self.window.title = title;
        }
        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            self.launched.section.list_width,
            self.controller.column_shown(),
        );
        let above = self.beside_pane();
        self.fit_split(sizes, f32::from(viewport.width), window, cx);
        self.load_column(cx);
        self.release_hidden_top(window, cx);
        self.header_row.width = f32::from(viewport.width) - sizes.sidebar;
        finished_diff_host::fit(self, window);
        if let Some(workspace) = self.diff_on_screen()
            && let shown = if self.full_diff() == Some(workspace.as_str()) {
                Placement::Full
            } else {
                self.placement(&workspace)
            }
            && let Some(pane) = self.diff.diffs.get(&workspace)
        {
            let width = if shown == Placement::Column {
                px(self.diff.column.px)
            } else {
                window.viewport_size().width
            };
            pane.resized(Size {
                width: u32::from(width),
                height: u32::from(window.viewport_size().height)
                    .saturating_sub(u32::from(size::TITLE_BAR))
                    .saturating_sub(u32::from(size::PANE_HEADER))
                    .saturating_sub(u32::from(DIFF_HEADER))
                    .saturating_sub(u32::from(px(above))),
            });
        }
    }

    fn sync_screen(&mut self) {
        let chord = self.controller.awaiting_button();
        let review = self.controller.workspaces().is_review_focused();
        self.controller
            .enter_screen(screens::shown(self.open_tab(), review));
        // A dropped chord takes its prompt with it.
        if chord && !self.controller.awaiting_button() {
            self.reports.notice = None;
        }
    }

    /// One row of the hold banner, above the pane of a held workspace.
    fn banner_height(&self) -> f32 {
        let held = self.controller.panel_workspace().is_some_and(|ws| {
            let cards = self.controller.workspaces().cards();
            cards
                .iter()
                .any(|card| card.ws == ws && card.face.hold.is_some())
        });

        if held {
            2.0_f32.mul_add(f32::from(space::S8), f32::from(size::TOOL_ROW))
        } else {
            0.0
        }
    }

    /// What lies above and below the pane, which the diff's height goes without.
    fn beside_pane(&self) -> f32 {
        if self.tops.shown.is_none() || self.full_diff().is_some() {
            return 0.0;
        }
        f32::from(pr_header::height(&header_host::header(self)))
            + self.banner_height()
            + self.top_line_height()
    }

    fn list_status(&self) -> Option<impl IntoElement + use<'_>> {
        let empty = self.controller.workspaces().cards().is_empty();
        let text = match workspace_list::shown(&self.link.list, empty, self.controller.restore())? {
            Shown::Failed(_) => "Workspaces unavailable",
            Shown::NoWorkspaces => empty_state::LIST_HINT,
            Shown::Loading | Shown::Restoring(_) => return None,
        };

        Some(
            div()
                .p(px(PAD))
                .text_color(rgb(self.launched.theme.color(Token::InkMuted).hex()))
                .child(text),
        )
    }

    /// No pane, overlay (a tab is one), cover or palette has it.
    fn list_has_keyboard(&self, window: &Window) -> bool {
        self.window.focus.is_focused(window)
            && !self.tops.focused
            && !self.side_list_focused()
            && self.layers.overlay == Overlay::None
            && self.layers.cover == Cover::None
    }

    fn list_caption(&self) -> Option<String> {
        view_caption(
            self.controller.arrangement(),
            self.controller.workspaces().cards(),
            self.controller.workspaces().hidden(),
        )
    }

    /// Scrolls to the cursor's card so its hover card has a card beside it.
    fn follow_cursor(&self) {
        if self.controller.peek(true).is_some() {
            self.scroll_to_cursor();
        }
    }

    fn scroll_to_cursor(&self) {
        if self.open_tab() == Some(Tab::Mine) {
            review_sidebar::reveal(self);
            return;
        }
        if self.controller.screen() == Screen::Reviews && self.open_tab() != Some(Tab::Prs) {
            review_sidebar::reveal_workspace(self);
            return;
        }
        let cursor = self
            .controller
            .workspaces()
            .rows()
            .iter()
            .position(|row| matches!(row, Row::Card { selected: true, .. }));

        if let Some(index) = cursor {
            // The caption is the list's first child when there is one.
            self.scrolls
                .list
                .scroll_to_item(index.saturating_add(usize::from(self.list_caption().is_some())));
        }
    }

    fn review_list(&self, width: f32, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let listed = self.listed_pull_requests();
        let pointer = list_pointer(cx, listed, self.link.state());

        review_sidebar::body(self, width, &pointer, window, cx).into_any_element()
    }

    /// The workspace whose hover card shows.
    fn peeked(&self, keyboard: bool) -> Option<&str> {
        let covered = self.layers.cover != Cover::None || self.layers.dialog == Dialog::Open;

        match self.menus.popover.open() {
            Some(Hung::Card(ws)) => Some(ws.as_str()),
            Some(_) => None,
            None => self.controller.peek(keyboard),
        }
        .filter(|_| !covered)
    }

    /// Shows its cursor only while it has the keyboard.
    fn workspace_list(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let keyboard = self.list_has_keyboard(window) || self.search.typing(window, cx);
        let view = workspace_list::View {
            keyboard,
            compact: self.controller.compact(),
            caption: self.list_caption(),
            grouped: self.controller.arrangement().grouping.is_some(),
            peek: self.peeked(keyboard),
            scroll: &self.scrolls.list,
            leaving: &self.removals.leaving,
        };

        workspace_list::list(
            self.controller.workspaces(),
            self.controller.restore(),
            &view,
            &self.launched.theme,
            &list_pointer(cx, self.listed_pull_requests(), self.link.state()),
        )
        .into_any_element()
    }

    /// Pull requests whose address the PR list holds.
    fn listed_pull_requests(&self) -> BTreeSet<(String, u64)> {
        self.controller
            .workspaces()
            .cards()
            .iter()
            .filter_map(pull_request)
            .filter(|(repo, number)| self.tabs.url_of(repo, *number).is_some())
            .map(|(repo, number)| (repo.to_owned(), number))
            .collect()
    }

    fn choose(
        &mut self,
        ws: &str,
        action: ob_gui_api::Action,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.reports.notice = None;
        self.focus_top(false);
        self.focus_turns(false);
        if self.open_tab() == Some(Tab::Mine) {
            self.show(Screen::Fleet, window, cx);
            self.sync_screen();
            list_search::clear(self, window, cx);
            self.go_to(ws, window, cx);
            if self.controller.collapsed() {
                self.controller.toggle_sidebar();
            }
            self.controller.reveal(ws);
        }
        let outcome = self.controller.run_on(ws, action);
        // A removal waits for its second key, which the list must hear, not an overlay.
        let confirms = self.controller.awaiting_confirm();
        self.carry_out(outcome, window, cx);
        self.sync_top(cx);
        if confirms {
            self.layers.overlay = Overlay::None;
            window.focus(&self.window.focus, cx);
        } else {
            self.focus_pane(window, cx);
        }
        cx.notify();
    }

    fn edit_workspace(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.edit_path(ws, (Path::new("."), None), window, cx);
    }

    fn edit_path(
        &mut self,
        ws: &str,
        (path, line): (&Path, Option<u32>),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.controller.open_workspace(ws) {
            return;
        }
        if self.diff.over.back.contains_key(ws) {
            self.reports.notice = Some("Close the open editor first".to_owned());
            return;
        }
        self.layers.overlay = Overlay::None;
        let full = self.placement(ws) == Placement::Full;
        if full {
            self.diff.column.close_full(ws);
        }
        let started = self.start_editor(ws, (path, line), window, cx);
        if full && started {
            let back = DiffReturn {
                pane: true,
                full: false,
            };
            self.diff.over.back.insert(ws.to_owned(), back);
        } else if full {
            self.diff.column.open_full(ws);
        }
    }

    fn pull_request_url(&self, ws: &str) -> Option<&str> {
        self.controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .and_then(pull_request)
            .and_then(|(repo, number)| self.tabs.url_of(repo, number))
    }

    fn silence_review(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(call) = self.pull_request_url(ws).map(silence_on_call) {
            self.carry_out(Outcome::Act(call), window, cx);
            cx.notify();
        }
    }

    fn open_pull_request(&mut self, ws: &str, cx: &Context<'_, Self>) {
        match self.pull_request_url(ws) {
            Some(url) => cx.open_url(url),
            None => self.reports.notice = Some(format!("No PR address for {ws}")),
        }
    }

    fn click_sidebar_toggle(&mut self, cx: &mut Context<'_, Self>) {
        // The click drops the chord, so its prompt is over.
        if self.controller.awaiting_button() {
            self.reports.notice = None;
        }
        self.controller.toggle_sidebar();
        cx.notify();
    }

    /// The sidebar foot's way to the Finished screen.
    fn finished_entry(&self, cx: &Context<'_, Self>) -> IconButton {
        let shell = cx.entity().downgrade();

        IconButton::new(
            "sidebar-finished",
            Lucide::Archive,
            "Finished workspaces",
            &self.launched.theme,
        )
        .on_press(SCREEN_FINISHED, move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.show(Screen::Finished, window, cx));
        })
    }

    fn sidebar_toggle(&self, cx: &Context<'_, Self>) -> IconButton {
        let (icon, action) = if self.controller.collapsed() {
            (Lucide::PanelLeftOpen, "Expand sidebar")
        } else {
            (Lucide::PanelLeftClose, "Collapse sidebar")
        };
        let shell = cx.entity().downgrade();

        IconButton::new("sidebar-toggle", icon, action, &self.launched.theme).on_press(
            SIDEBAR_TOGGLE,
            move |_, _, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.click_sidebar_toggle(cx);
                });
            },
        )
    }

    /// A glyph stands for the note the full sidebar spells out.
    fn rail_column(&self, cx: &Context<'_, Self>) -> Div {
        // The rail draws no hover card, so its plates open no popover.
        let pointer = workspace_list::Pointer {
            hover: rail_hover(cx),
            ..list_pointer(cx, self.listed_pull_requests(), self.link.state())
        };
        let shell = cx.entity().downgrade();
        // The rail goes with the screen, so nothing would tell it the pointer left.
        let pick: rail::Pick = Rc::new(move |ws, window, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.controller.release();
                shell.go_to(ws, window, cx);
                shell.controller.reveal(ws);
            });
        });
        // The leader chord's prompt needs no glyph.
        let note = self
            .reports
            .notice
            .as_ref()
            .filter(|_| !self.controller.awaiting_button());
        let problem = note.map(|message| {
            let glyph = div().child(
                Icon::new(Lucide::MessageSquare)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(rgb(self.launched.theme.color(Token::InkMuted).hex())),
            );

            Tooltip::new("rail-problem", message.clone(), glyph, &self.launched.theme)
        });

        div()
            .w(px(f32::from(size::RAIL)))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .border_r_1()
            .border_color(rgb(self.launched.theme.color(Token::Line).hex()))
            .children(problem)
            .child(div().flex_1().min_h_0().w_full().child(
                if self.controller.screen() == Screen::Armada {
                    self.armada_rail(&pointer.armada, cx)
                } else {
                    rail::plates(
                        self.controller.workspaces(),
                        &self.launched.theme,
                        &pick,
                        &pointer,
                        rail::Marks {
                            restore: self.controller.restore(),
                            leaving: &self.removals.leaving,
                        },
                    )
                    .into_any_element()
                },
            ))
            .child(self.finished_entry(cx))
            .child(self.sidebar_toggle(cx))
    }

    fn armada_rail(
        &self,
        hands: &workspace_list::ArmadaHands,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let shell = cx.entity().downgrade();
        let pick: rail::Pick = Rc::new(move |name, window, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                armada_host::select(shell, name, window, cx);
            });
        });

        rail::armadas(
            self.controller.workspaces(),
            self.tabs.armada_shown().selected(),
            &self.launched.theme,
            &pick,
            hands,
        )
        .into_any_element()
    }

    fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(row) = SCREENS.iter().find(|row| row.screen == screen) {
            self.show_screen(row, window, cx);
        }
    }

    fn list_column(&self, width: f32, window: &Window, cx: &Context<'_, Self>) -> Div {
        let armada = self.controller.screen() == Screen::Armada;

        div()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .border_r_1()
            .border_color(rgb(self.launched.theme.color(Token::Line).hex()))
            // the armada list has no search and says nothing of workspaces
            .children((!armada).then(|| self.search.row(&self.launched.theme)))
            .children((!armada).then(|| self.list_status()).flatten())
            .child(div().flex_1().min_h_0().overflow_hidden().child(
                match self.controller.screen() {
                    Screen::Reviews => self.review_list(width, window, cx),
                    Screen::Armada => armada_sidebar::body(self, cx),
                    Screen::Fleet
                    | Screen::Orchestrator
                    | Screen::Work
                    | Screen::Prs
                    | Screen::Repos
                    | Screen::Running
                    | Screen::Checks
                    | Screen::Finished
                    | Screen::Audit
                    | Screen::Perf => self.workspace_list(window, cx),
                },
            ))
            .children(self.list_note())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_between()
                    .child(self.finished_entry(cx))
                    .child(self.sidebar_toggle(cx)),
            )
    }

    /// The one row under the header. What the server could not read goes to the error icon.
    fn top_line(
        &self,
        prepared: Option<&(TopView, Option<String>)>,
        cx: &Context<'_, Self>,
    ) -> Option<Div> {
        let (view, note) = prepared?;
        view.notes.iter().for_each(|text| lines_view::fault(text));
        let clicked = cx.weak_entity();
        let on_click: top_view::OnClick = Rc::new(move |click, window, cx| {
            clicked
                .update(cx, |shell, cx| shell.click_top(click, window, cx))
                .unwrap_or_default();
        });
        let row = top_view::row(
            view,
            note.as_deref(),
            self.link.down(),
            &self.launched.theme,
            &on_click,
        )?;
        let edge = rgb(self.launched.theme.color(edge_of(self.tops.focused)).hex());

        Some(
            div()
                .flex_none()
                .border_t_1()
                .border_color(edge)
                .child(header_row::draw(self, "top", row, 0.0, cx)),
        )
    }

    fn top_line_height(&self) -> f32 {
        if self
            .tops
            .shown
            .as_ref()
            .is_some_and(|top| top.host.has_row())
        {
            f32::from(size::PANE_HEADER) + TOP_BORDER
        } else {
            0.0
        }
    }

    /// The list card of the workspace whose panels show.
    fn panel_card(&self) -> Option<&Card> {
        let ws = self.controller.panel_workspace()?;
        self.controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
    }

    fn hold_banner(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let ws = self.controller.panel_workspace()?;
        let card = self.panel_card()?;
        let hold = card.face.hold.as_ref()?;
        let link = |wait: &HoldWait| {
            (wait.url.is_some() || wait.ws.is_some() || wait.checks)
                .then(|| Self::wait_click(wait.clone(), cx))
        };
        let thaw = hold.thaw.then(|| {
            let call = thaw_call(ws);
            let click: hold_banner::Click = Box::new(cx.listener(move |this, _, window, cx| {
                this.carry_out(Outcome::Act(call.clone()), window, cx);
            }));

            click
        });

        Some(
            hold_banner::banner(
                hold,
                status_bar::epoch_ms(),
                &link,
                thaw,
                &self.launched.theme,
            )
            .into_any_element(),
        )
    }

    fn wait_click(wait: HoldWait, cx: &Context<'_, Self>) -> hold_banner::Click {
        Box::new(cx.listener(move |this, _, window, cx| {
            if let Some(url) = &wait.url {
                cx.open_url(url);
            } else if let Some(ws) = &wait.ws {
                this.go_to(ws, window, cx);
            } else if let Some(row) = SCREENS.iter().find(|row| row.screen == Screen::Checks) {
                this.show_screen(row, window, cx);
            }
        }))
    }

    fn body(&mut self, window: &Window, cx: &Context<'_, Self>) -> Div {
        let orchestrating = self.layers.overlay == Overlay::Tab(Tab::Orchestrator);
        let header = header_host::header_bar(self, cx);
        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            self.launched.section.list_width,
            self.controller.column_shown(),
        );
        // With no sidebar, what it says stands beside the pane.
        let hidden = self.controller.column_shown() == Column::Hidden;
        let pane = self.pane_area(window, sizes, cx);
        let prepared = self.tops.shown.as_mut().map(TopState::prepare);
        let top = self.top_line(prepared.as_ref(), cx);
        let main = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(header)
            .children(top)
            .children(hidden.then(|| self.list_status()).flatten())
            .children((!orchestrating).then(|| self.hold_banner(cx)).flatten())
            .children(pane.map(|pane| div().flex_1().min_h_0().w_full().child(pane)))
            .children(hidden.then(|| self.list_note()).flatten());
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .children(match self.controller.column_shown() {
                Column::List => Some(self.list_column(sizes.sidebar, window, cx)),
                Column::Rail => Some(self.rail_column(cx)),
                Column::Hidden => None,
            })
            .child(main)
    }

    /// The summary row and every turn, for whichever pane shows them.
    fn turns_content(&mut self, ws: &str, cx: &Context<'_, Self>) -> AnyElement {
        let Some(top) = self.tops.shown.as_mut().filter(|top| top.host.ws() == ws) else {
            return self.unavailable("No turns here");
        };
        let summary = top.turns.summary();
        let count = top.turns.line_count();
        top.follow_turn(top.turns.selected_line());
        // The list draws its rows after this frame's failures are taken.
        if let Some(row) = top.turns.lines_in(0..1).first() {
            lines_view::kept_off(row);
        }
        let theme = &self.launched.theme;
        let body = if top.turns.has_turns() {
            let rows = cx.processor(|this, range, _, cx| this.turn_rows(range, cx));
            uniform_list("turns-rows", count, rows)
                .size_full()
                .p(px(f32::from(size::DRAWER_PAD)))
                .font_family(fonts::MONO)
                .track_scroll(&top.turns_scroll)
                .into_any_element()
        } else {
            lines_view::grid(&top.turns.lines(), theme, &|_, line| {
                line.into_any_element()
            })
            .into_any_element()
        };

        turns_summary(theme, &summary)
            .size_full()
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .into_any_element()
    }

    /// The turn lines on screen: a long session has far more than it draws.
    fn turn_rows(&self, range: Range<usize>, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        let Some(top) = self.tops.shown.as_ref() else {
            return Vec::new();
        };
        let shell = cx.entity().downgrade();
        let start = range.start;

        top.turns
            .lines_in(range)
            .iter()
            .zip(start..)
            .map(|(row, index)| {
                if lines_view::kept_off(row) {
                    // The list sizes every row from its first one.
                    return div().h(px(f32::from(size::TOOL_ROW))).into_any_element();
                }
                let line = lines_view::grid_line(row, &self.launched.theme)
                    .clickable_unless(row.selected, &self.launched.theme);
                turn_row(shell.clone(), index, line)
            })
            .collect()
    }

    /// Drawn panes hand over their failures as they are built, so this comes after them.
    fn log_standing_failures(&mut self) {
        if let ListState::Failed(message) = &self.link.list {
            lines_view::fault(message);
        }
        if let Some(message) = lines_view::older_notice() {
            lines_view::fault(message);
        }
        for (workspace, message) in self.diff.error.iter().chain(&self.diff.switch_error) {
            lines_view::fault(&format!("{workspace}: {message}"));
        }
        if let Some(message) = self.running.model.failure() {
            lines_view::fault(message);
        }
        for card in self.controller.workspaces().cards() {
            if let Some(error) = &card.face.remove_error {
                lines_view::fault(&format!("{}: removal failed: {error}", card.ws));
            }
        }
        self.reports
            .errors
            .stand(status_bar::epoch_ms(), &lines_view::take_faults());
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        if let Some(screensaver) = screensaver_host::layer(self, cx) {
            return screensaver;
        }
        self.prepare_frame(window, cx);
        let listed = self.controller.workspaces().cards();
        self.removals
            .leaving
            .retain(|ws, before| still_leaving(listed, ws, before));
        let full = view_mode_host::full(self);
        let main = panel_glue::panel_over_body(self, cx)
            .or_else(|| self.full_diff_area(window, cx))
            .or_else(|| {
                full.as_ref()
                    .map(|(ws, side)| view_mode_host::area(self, ws, *side, cx))
            })
            .unwrap_or_else(|| self.body(window, cx).into_any_element());
        self.log_standing_failures();
        div()
            .size_full()
            .typeset(text::LABEL)
            .font_features(FontFeatures::disable_ligatures())
            .flex()
            .flex_col()
            .track_focus(&self.window.focus)
            .key_context(kit::CONTEXT)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.leave_full_diff(event);
                if this.close_needed_on_escape(event)
                    || header_host::on_log_escape(this, event, window, cx)
                    || this.on_palette_key(event, window, cx)
                    || this.on_shortcuts(event, window, cx)
                    || this.on_leader(event, window, cx)
                    || chords_host::on_chord(this, event, window, cx)
                    || this.on_pane_chord(event, window, cx)
                    || this.on_tab_chord(event, window, cx)
                {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key(event, window, cx);
            }))
            .bg(rgb(self.launched.theme.color(Token::Deck).hex()))
            .text_color(rgb(self.launched.theme.color(Token::Ink).hex()))
            .child(full.as_ref().map_or_else(
                || self.title_bar(cx),
                |(ws, side)| view_mode_host::bar(self, ws, *side, cx),
            ))
            .children(self.disconnected_banner(cx))
            .child(main)
            .children(full.is_none().then(|| self.status_bar(cx)))
            .children(self.needed_layer(cx))
            .children(self.milestones_layer(cx))
            .children(self.gallery_layer())
            .children(self.shortcuts_layer(cx))
            .child(screensaver_host::watcher(self))
            .into_any_element()
    }
}

#[derive(Default)]
struct PaneScrolls {
    reviews: ScrollHandle,
    checks: UniformListScrollHandle,
    finished: ScrollHandle,
    audit: ScrollHandle,
    changelog_news: ScrollHandle,
    changelog_technical: ScrollHandle,
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Posted(Tab),
    Armada,
    /// A finished workspace started again.
    Restarted,
    Review(String),
    Bound(Tab),
    Looped,
    /// Names the repo of an answered Fix main; a Stop names none.
    FixPressed(Option<String>),
    Started {
        repo: String,
        id: String,
    },
}

impl Reply {
    fn of(tab: Tab, call: &ActionCall) -> Self {
        let word = |name: &str| call.args.get(name).and_then(|value| value.as_str());
        match (call.action, word("repo"), word("id")) {
            (Action::BindingRun, ..) => Self::Bound(tab),
            (Action::LoopStart, ..) => Self::Looped,
            (Action::ReviewSend | Action::ReviewDismiss, ..) if word("workspace").is_some() => {
                Self::Review(word("workspace").unwrap_or_default().to_owned())
            }
            (Action::Start, Some(repo), Some(id)) => Self::Started {
                repo: repo.to_owned(),
                id: id.to_owned(),
            },
            _ => Self::Posted(tab),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DiffKey {
    Ignored,
    Used,
    ToggleFull,
}

#[derive(Default)]
struct DiffOver {
    full: Option<String>,
    /// The diff comes back, reloaded, when the editor exits.
    back: HashMap<String, DiffReturn>,
    peek: Panel,
    /// The scope and turn reads in flight, by workspace.
    switches: HashMap<String, Switch>,
}

struct Switch {
    loader: Loader,
    then: Then,
    _task: Task<()>,
}

/// What a switch does once its read lands.
#[derive(Default)]
struct Then {
    file: Option<(String, String)>,
    code: Option<CodeRef>,
    /// Open the file of `code` when the diff does not hold it.
    or_edit: bool,
    /// Set until the read that opens the pane lands, whichever switch carries it.
    opening: Option<Opening>,
}

/// What opened the diff, which says what a failed read undoes.
#[derive(Debug, Clone, Copy)]
enum Opening {
    Toggle,
    Cover,
    Editor,
}

/// Hands a finished read to the shell, which may move the keyboard.
fn land(
    window: AnyWindowHandle,
    shell: &WeakEntity<Shell>,
    (ws, read): (String, Option<Result<Loaded, String>>),
    cx: &mut AsyncApp,
) {
    window
        .update(cx, |_, window, cx| {
            shell
                .update(cx, |shell, cx| shell.switched(ws, read, window, cx))
                .unwrap_or_default();
        })
        .unwrap_or_default();
}

#[derive(Debug, Clone, Copy)]
struct DiffReturn {
    pane: bool,
    full: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// A tab's prompt.
    Popup,
    /// On a review chunk.
    Note,
    /// Asked of a proposal.
    Change,
    Denial,
    Comment,
}

const fn tab_place(tab: Tab) -> Place {
    match tab {
        Tab::Work => Place::Work,
        Tab::Prs | Tab::Mine => Place::Reviews,
        Tab::Perf => Place::Perf,
        Tab::Checks => Place::Checks,
        Tab::Running => Place::Running,
        Tab::Repos => Place::Repos,
        Tab::Finished => Place::Finished,
        Tab::Audit => Place::Audit,
        Tab::Armada => Place::Armada,
        Tab::Changelog => Place::Changelog,
        Tab::Settings => Place::Settings,
        Tab::Welcome => Place::Welcome,
        Tab::Orchestrator => Place::Window,
    }
}

/// A note left open in an overlay that is not showing does not count. A denial and a note on a proposal are listed
/// only while their pane has the keyboard.
fn is_typing(overlay: Overlay, open: &[Field]) -> bool {
    overlay == Overlay::Composer
        || open.iter().any(|field| match field {
            Field::Popup | Field::Comment | Field::Denial | Field::Change => true,
            Field::Note => overlay == Overlay::Review,
        })
}

const TOP_BORDER: f32 = 1.0;

const BOARDS_READ_LIMIT: Duration = Duration::from_secs(60);

/// A Super (Cmd) chord takes its own name, so no key action reads it as the bare key.
pub(crate) fn key_of(keystroke: &gpui::Keystroke) -> Key {
    let modifiers = [
        (keystroke.modifiers.control, Modifiers::CTRL),
        (keystroke.modifiers.shift, Modifiers::SHIFT),
        (keystroke.modifiers.alt, Modifiers::ALT),
        (keystroke.modifiers.platform, Modifiers::SUPER),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier));
    let name = if keystroke.modifiers.platform {
        format!("super-{}", keystroke.key)
    } else {
        keystroke.key.clone()
    };

    Key { name, modifiers }
}

/// I the chat composer, L work waiting for local review.
fn overlay_chord(event: &KeyDownEvent) -> Option<Overlay> {
    if is_toggle_composer(event) {
        Some(Overlay::Composer)
    } else if is_toggle_review(event) {
        Some(Overlay::Review)
    } else {
        None
    }
}

const fn edge_of(focused: bool) -> Token {
    if focused { Token::Focus } else { Token::Line }
}

fn rail_hover(cx: &Context<'_, Shell>) -> workspace_list::Hover {
    let held = cx.entity().downgrade();

    Rc::new(move |ws, over, _, cx| {
        let _gone = held.update(cx, |shell, cx| {
            if shell.controller.hover(ws, over) {
                cx.notify();
            }
        });
    })
}

fn list_pointer(
    cx: &Context<'_, Shell>,
    listed: BTreeSet<(String, u64)>,
    server: Server,
) -> workspace_list::Pointer {
    let clicked = cx.entity().downgrade();
    let hovered = clicked.clone();
    let chosen = clicked.clone();
    let opened = clicked.clone();

    workspace_list::Pointer {
        server,
        open: Rc::new(move |ws, window, cx| {
            let _gone = opened.update(cx, |shell, cx| {
                shell.go_to(ws, window, cx);
            });
        }),
        toggle_armada: {
            let armada = clicked.clone();

            Rc::new(move |name, window, cx| {
                let _gone = armada.update(cx, |shell, cx| {
                    armada_host::pick(shell, name, window, cx);
                });
            })
        },
        toggle: Rc::new(move |block, _, cx| {
            let _gone = clicked.update(cx, |shell, cx| {
                shell.controller.toggle_block(block);
                cx.notify();
            });
        }),
        hover: Rc::new(move |ws, over, _, cx| {
            let _gone = hovered.update(cx, |shell, cx| {
                let held = shell.controller.hover(ws, over);
                let input = Input::Over(Hung::Card(ws.to_owned()), over);
                if popover_glue::feed(shell, input, cx) || held {
                    cx.notify();
                }
            });
        }),
        choose: Rc::new(move |ws, action, window, cx| {
            let chosen = chosen.clone();
            let ws = ws.to_owned();
            // The menu gives the keyboard back as it closes, so act after that.
            window.defer(cx, move |window, cx| {
                let _gone = chosen.update(cx, |shell, cx| shell.choose(&ws, action, window, cx));
            });
        }),
        armada: armada_hands(cx, server),
        listed: Rc::new(move |repo, number| listed.contains(&(repo.to_owned(), number))),
        silence: {
            let shell = cx.entity().downgrade();

            Rc::new(move |ws, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.silence_review(ws, window, cx));
            })
        },
    }
}

fn armada_hands(cx: &Context<'_, Shell>, server: Server) -> workspace_list::ArmadaHands {
    let paused = cx.entity().downgrade();
    let ended = paused.clone();

    workspace_list::ArmadaHands {
        server,
        pause: Rc::new(move |name, pause, _, cx| {
            let _gone = paused.update(cx, |shell, cx| shell.pause_armada(name, pause, cx));
        }),
        end: Rc::new(move |name, ending, window, cx| {
            let ended = ended.clone();
            let name = name.to_owned();
            // The menu gives the keyboard back as it closes, so ask after that.
            window.defer(cx, move |window, cx| {
                let _gone = ended.update(cx, |shell, cx| {
                    armada_host::end(shell, &name, ending, window, cx);
                });
            });
        }),
    }
}

fn turn_row(shell: WeakEntity<Shell>, index: usize, line: Div) -> AnyElement {
    line.id(("turn-row", index))
        .on_press(TURNS_ROW, move |_, window, cx| {
            shell
                .update(cx, |shell, cx| shell.click_turns(index, window, cx))
                .unwrap_or_default();
        })
        .into_any_element()
}

fn turns_summary(theme: &Theme, summary: &ViewLine) -> Div {
    div()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(lines_view::grid(
            std::slice::from_ref(summary),
            theme,
            &|_, line| line.into_any_element(),
        ))
}

fn on_first_frame(options: Options, started: Instant, cx: &App) {
    if options.report_first_frame {
        writeln!(
            std::io::stderr(),
            "first_frame_ms={:.1}",
            started.elapsed().as_secs_f64() * 1000.0
        )
        .unwrap_or_default();
    }
    if options.exit_after_first_frame {
        cx.quit();
    }
}

fn bell_timer(cx: &Context<'_, Shell>) -> Task<()> {
    let half = Duration::from_millis(u64::from(motion::BELL_BLINK_MS));
    cx.spawn(async move |this, cx| {
        loop {
            cx.background_executor().timer(half).await;
            if !matches!(this.update(cx, Shell::bell_tick), Ok(true)) {
                break;
            }
        }
    })
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let begun = Instant::now();
        click_log::on_screen(self.controller.screen(), cx);
        sdk_view::prepare(self, window, cx);
        if std::mem::take(&mut self.more.menu.stale) {
            self.more.menu.open = None;
            cx.defer_in(window, more_host::open_more);
        }
        if self
            .panes
            .take_replaced()
            .is_some_and(|old| old.is_focused(window))
        {
            cx.defer_in(window, Self::focus_tab);
        }
        cx.defer_in(window, review_agent::hand_on_keys);
        self.watch_needed(cx);
        popout_host::sync(self, cx);
        artifacts_host::sync(self, cx);
        findings_glue::sync(self, cx);
        inbox_host::sync(self, cx);
        feedback_host::sync(self, cx);
        // a browser in its own window is synced by that window
        if !popout_host::out(self, popout_host::Panel::Browser) {
            browser_host::sync(self, window, cx);
        }
        review_sidebar::sync_yours(self);
        popover_glue::prune(self, cx);
        pending_side::sync(self);
        requests_side::sync(self);
        proposals_side::sync(self, cx);
        if let Some(ws) = self.link.focus.take() {
            cx.defer_in(window, move |shell, window, cx| {
                screensaver_host::close(shell, window, cx);
                shell.go_to(&ws, window, cx);
                window.activate_window();
            });
        }
        self.link.focus.show(self.controller.workspaces().focused());
        let element = self.build(window, cx);
        self.frames.stats.record(begun.elapsed());
        if self.launched.options.report_frames {
            probe_host::write(self, cx);
            writeln!(std::io::stderr(), "frame").unwrap_or_default();
        }

        element
    }
}

fn animated_section(
    launch: &Launch,
    window: &Window,
    cx: &mut Context<'_, Shell>,
) -> GuiViewsSection {
    let section = views_section(&launch.settings, launch.options);
    glyph_motion::configure(section.animate && !launch.options.report_frames, window, cx);

    section
}

fn views_section(settings: &Settings, options: Options) -> GuiViewsSection {
    let section = settings
        .sock
        .as_ref()
        .map_or_else(GuiViewsSection::default, |sock| worker::load_section(sock));
    // a scripted run counts renders as answers to its steps, so the cursor holds still
    GuiViewsSection {
        cursor_blink: section.cursor_blink && !options.report_frames,
        ..section
    }
}

fn requests_host<T>(root: &Path, daemon: Option<Daemon>, stub: Option<&T>) -> RequestsHost {
    let refused = requests_refused(under_agent(), stub);
    RequestsHost::new(root.to_path_buf(), daemon, refused).on_stub(stub)
}

fn proposals_host<T>(root: &Path, daemon: Option<Daemon>, stub: Option<&T>) -> ProposalsHost {
    let refused = requests_refused(under_agent(), stub);
    ProposalsHost::new(root.to_path_buf(), daemon, refused).on_stub(stub)
}

fn request_daemon(settings: &Settings) -> Option<Daemon> {
    settings.sock.clone().map(|sock| {
        Daemon::new(
            sock,
            std_duration(GuiViewsSection::default().request_timeout),
        )
    })
}

fn capped_diffs(root: &Path, theme: &Theme, daemon: Option<Daemon>, cap: u16) -> Diffs {
    let mut diffs = Diffs::new(root.to_path_buf(), theme.clone(), daemon);
    diffs.set_cap(cap);
    diffs
}

fn request_presses(shell: WeakEntity<Shell>) -> requests_view::OnPress {
    Rc::new(move |name, _, cx| {
        shell
            .update(cx, |shell, cx| shell.press_request(name, cx))
            .unwrap_or_default();
    })
}

#[cfg(test)]
#[path = "shell_tests.rs"]
mod tests;
