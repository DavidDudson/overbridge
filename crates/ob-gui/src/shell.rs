use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use crate::checks_view::{self, ChecksPick};
use crate::hold_banner;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, AsyncApp, AsyncWindowContext, ClickEvent,
    ClipboardItem, Context, Deferred, Div, DragMoveEvent, Empty, Entity, FocusHandle, FontFeatures,
    IntoElement, KeyDownEvent, ListAlignment, ListOffset, ListState as VirtualList, Render,
    ScrollHandle, ScrollStrategy, SharedString, Stateful, Subscription, Task,
    UniformListScrollHandle, WeakEntity, Window, deferred, div, list, px, relative, rgb,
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
use ob_browser::{Backing, SlotAction};
use ob_gui_api::metrics::{motion, size, space, text};
use ob_gui_api::{
    Activity, Card, CiMark, Header, HoldWait, Key, KeyOutcome, Modifiers, Pane as _, Row, Size,
    Target, Theme, Token, key_name,
};
use ob_gui_chat::ChatSection;
use ob_gui_diff::PatchAction;
use ob_gui_diff_gpui::{DiffPane, Effect, OnPick, Pick, SCOPES, scope_label};
use ob_gui_fixture::Scenario;
use ob_gui_views::{
    ActionCall, FetchError, Goto, Grouping, GuessLine, GuiViewsSection, LEVEL_FIELDS, LevelField,
    PerfView, PerfWindow, TableSort, TopView, TurnsIntent, ViewLine, WorklistScope, cleanup_call,
    start_call, std_duration, thaw_call,
};
use ob_proto::gui::{AgentSettings, Components, LevelMapping, LocalWork, TopMenu, WorkRow};
use ob_terminal_gpui::{PaneKind, session_id};

use crate::actions::{self, Actions, DOWN};
use crate::agent_heading::AgentHeading;
use crate::agent_picker;
use crate::agent_picker_view::{self, PickerPress};
use crate::agent_usage_view::{OnUsage, UsageInput};
use crate::app_log;
use crate::apps_menu::{self, AppsMenu};
use crate::armada_screen::{self, ArmadaInput};
use crate::bench::Usage;
use crate::card_menu::pull_request;
use crate::chords::{
    CHORDS, TabMove, is_close_tab, is_full_diff, is_help, is_leave, is_next_needed,
    is_next_waiting, is_open_editor, is_resume, is_toggle_agent, is_toggle_composer,
    is_toggle_diff, is_toggle_perf, is_toggle_proposals, is_toggle_requests, is_toggle_review,
    is_toggle_shell, is_toggle_top, is_toggle_turns, is_zoom_side, plain_alt, tab_move,
    under_agent,
};
use crate::composer_host::{ComposerHost, Send};
use crate::controller::{Controller, DIFF_KEY, OPEN_PALETTE, Outcome, SHELL_KEY};
use crate::controls::button::{Button, Variant};
use crate::controls::clickable::Clickable as _;
use crate::controls::icon_button::IconButton;
use crate::controls::paint;
use crate::controls::segmented_control::SegmentedControl;
use crate::daemon::{self, Daemon};
use crate::diff_column::{DiffColumn, HeaderRoom, Placement, Width};
use crate::diffs::{Diffs, Loaded, Loader, Patched};
use crate::disconnected_banner::{Banner, banner};
use crate::empty_state;
use crate::error_log::ErrorLog;
use crate::finished_view;
use crate::fonts::Typeset as _;
use crate::frame_stats::FrameStats;
use crate::full_diff::{self, read_label};
use crate::indicators;
use crate::indicators_view;
use crate::key_groups::Place;
use crate::launch;
use crate::layout::{Column, Layout, diff_files, layout, review_list, running_panel};
use crate::layout::{Edge, Fit, Right, RightPanel, Shows, Split, fit, summary_height};
use crate::layout_file::{self, Saved};
use crate::lines_view;
use crate::lucide::Lucide;
use crate::matches_panel::{LevelsPress, LevelsView, matches_panel};
use crate::more_menu::{self, Facts, More, Row as MoreRow, item_url};
use crate::needed::{self, Needed, Spot};
use crate::needed_view;
use crate::options::Options;
use crate::orchestrator;
use crate::orchestrator_thread::{Answering, OrchestratorThread};
use crate::overlays::command_palette::{self, CommandPalette};
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::overlays::dialog::Dialog as ConfirmDialog;
use crate::overlays::shortcuts::Shortcuts;
use crate::overlays::tooltip::Tooltip;
use crate::palette_model::{self, Choice, HeaderEntry};
use crate::pane_frame::PaneFrame;
use crate::panel::Panel;
use crate::perf_view;
use crate::pr_header::{self, HeaderAction};
use crate::pr_header_view::{self, AppsBar, Bar, MergeButton, OnPress, Press};
use crate::pr_log::{self, PrLog, Source};
use crate::pr_merge::{self, Merges, Target as MergeTarget};
use crate::proposals_host::{self, ProposalsHost};
use crate::rail;
use crate::removal;
use crate::removal_view;
use crate::repos_view::{self, ReposScreen};
use crate::requests_host::{Job, RequestsHost};
use crate::requests_view;
use crate::review_diff::{DiffJob, ReadDiffs, ReviewDiff};
use crate::review_host::{self, ReviewHost};
use crate::running::{self, Destination};
use crate::running_view::{self, RunningScreen};
use crate::screens::{self, SCREENS, Screen};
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
use crate::top_state::{Drawer, TopState};
use crate::top_view;
use crate::turns_host::TurnsHost;
use crate::work_bar::{
    blocked_toggle, group_switch, level_switch, scope_switch, view_switch, work_bar,
};
use crate::work_detail::{PanelActions, work_detail};
use crate::work_graph::{GraphInput, OnInput, controls, work_graph};
use crate::work_picks::{PickActions, work_picks};
use crate::work_table::{Clicks, work_table};
use crate::worker::{self, Event, Link, Settings, Signal, open_link};
use crate::workspace_list::{self, ListState, Shown};
use crate::{component_gallery, gallery, kit, stub};
use ob_gui_views::{PrKind, ViewKey};

#[cfg(not(test))]
use crate::worker::start as start_link;

#[cfg(test)]
const fn start_link(_: Option<&str>, _: &Settings) -> Option<Link> {
    None
}

const PAD: f32 = 8.0;
const NO_ORCHESTRATOR: &str = "No orchestrator terminal to answer in";
const PERF_REFRESH: &str = "/refresh/perf?force=1&async=1";
const RECENTS: usize = 5;
pub(crate) const SHORTCUTS: &str = "app/shortcuts";
const SHEET_STEP: f32 = 60.0;
const DIFF_HEADER: u16 = size::PANE_HEADER;
const TOP_BORDER: f32 = 1.0;
const BENEATH: f32 = 0.4;
const ASK_BENEATH: u16 = 2 * size::PANE_HEADER;

const fn header_height(placement: Placement) -> u16 {
    match placement {
        Placement::Column => 2 * DIFF_HEADER,
        Placement::Full | Placement::Hidden => DIFF_HEADER,
    }
}
#[path = "panel_host.rs"]
mod panel_host;
#[path = "split_view.rs"]
mod split_view;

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

fn hidden_label(files: usize, lines: u64) -> String {
    let file = if files == 1 { "file" } else { "files" };
    let line = if lines == 1 { "line" } else { "lines" };
    format!("{files} {file}, {lines} {line} hidden")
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
    Requests,
    Proposals,
    Review,
    Composer,
    Tab(Tab),
}

impl Overlay {
    const fn is_panel(self) -> bool {
        matches!(self, Self::Requests | Self::Proposals)
    }

    const fn covers(self) -> bool {
        !matches!(self, Self::None) && !self.is_panel()
    }
}

struct PanelScroll {
    handle: ScrollHandle,
    anchor: Option<(&'static str, usize, usize)>,
    /// The proposal's text, drawn only where it is on screen since it can be a whole file.
    proposal: VirtualList,
    foot: ScrollHandle,
    said: Vec<ViewLine>,
    text: Rc<[ViewLine]>,
}

/// Drawn past each edge of the list, so a scroll shows no gap.
const LIST_OVERDRAW: f32 = 200.0;

impl Default for PanelScroll {
    fn default() -> Self {
        Self {
            handle: ScrollHandle::default(),
            anchor: None,
            foot: ScrollHandle::new(),
            said: Vec::new(),
            proposal: VirtualList::new(0, ListAlignment::Top, px(LIST_OVERDRAW)),
            text: Rc::from([]),
        }
    }
}

impl PanelScroll {
    /// Take in the text to draw. A changed text is measured again and scrolled to afresh.
    fn show(&mut self, rows: Vec<ViewLine>) {
        let same = rows.len() == self.text.len()
            && rows
                .iter()
                .zip(self.text.iter())
                .all(|(new, old)| new.spans == old.spans);
        if !same {
            self.proposal.reset(rows.len());
            self.anchor = None;
        }
        self.text = rows.into();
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fold {
    Open,
    Folded,
}

impl Fold {
    const fn of(open: bool) -> Self {
        if open { Self::Open } else { Self::Folded }
    }

    const fn toggled(self) -> Self {
        match self {
            Self::Open => Self::Folded,
            Self::Folded => Self::Open,
        }
    }
}

/// What a drag of the main split's divider carries.
struct SplitDrag;

/// What a drag of the right drawer's divider carries.
struct RightDrag;
struct LeftDrag;
struct BottomDrag;

/// Which edge a divider sits on, and how far in from it.
#[derive(Debug, Clone, Copy)]
enum Divider {
    Right(f32),
    Left(f32),
    Bottom(f32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Drag {
    Idle,
    /// The divider moved and is not yet saved.
    Held,
}

/// The drawers, one layout for every workspace, and where it is kept.
struct Drawers {
    right: Right,
    /// The right drawer was reopened at start and has not been given the keyboard.
    idle: bool,
    /// Whether the open right drawer was too narrow to draw last frame.
    unseen: bool,
    /// The turns.
    left: Edge,
    /// The top pane.
    bottom: Edge,
    drag: Drag,
}

/// The panel under the context header. It folds on every workspace at once.
struct ContextPanel {
    /// The ticket filter; its text follows the pane's.
    filter: Entity<InputState>,
    fold: Fold,
}

pub(crate) struct Shell {
    started: Instant,
    options: Options,
    theme: Theme,
    controller: Controller,
    settings: Settings,
    /// Dropping it removes its socket.
    stub: Option<ob_gui_fixture::Server>,
    cover: Cover,
    gallery_scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    held_scroll: ScrollHandle,
    pane_scrolls: PaneScrolls,
    review_diff: ReviewDiff,
    dialog: Dialog,
    shortcuts_scroll: ScrollHandle,
    perf_widgets: perf_view::Widgets,
    /// Opened by `?`, so the shell had the keyboard and keeps it when the sheet closes.
    shortcuts_by_key: bool,
    /// Dropping it stops the watch from reaching the window.
    _theme_task: Option<Task<()>>,
    /// The `gui-views` section as served at start.
    section: GuiViewsSection,
    actions: Actions,
    removals: Removals,
    merges: Merges,
    /// A prompt for the next key, or why an action failed.
    notice: Option<String>,
    errors: ErrorLog,
    needed: needed::Menu,
    palette: Option<PaletteState>,
    /// Newest first.
    recents: Vec<SharedString>,
    focus: FocusHandle,
    /// For a finished read that moves the keyboard.
    window: AnyWindowHandle,
    reported: bool,
    stats: FrameStats,
    bench: Option<Task<()>>,
    top: Option<TopState>,
    /// The panels of a screen that draws none, still fed by their reads.
    parked: Option<TopState>,
    /// The workspace whose terminal the last frame attached.
    attached: Option<String>,
    /// Why the workspace list cannot be filled: the server is away, replied badly or was never named.
    list_state: ListState,
    /// How the list's change stream stands, and when it last sent a frame.
    link: ServerLink,
    heard: Rc<Cell<Option<Instant>>>,
    running_apps: Option<u32>,
    components: Option<Rc<Components>>,
    running: RunningScreen,
    repos: ReposScreen,
    list: Option<(Link, Task<()>)>,
    top_focused: bool,
    terminals: Terminals,
    /// The focus of an agent pane just replaced, which the next frame hands on.
    replaced: Option<FocusHandle>,
    /// Some while a replacement check runs, true when another is owed.
    reviving: Option<bool>,
    shells: HashSet<String>,
    /// Until the editor exits.
    editors: HashMap<String, Vec<String>>,
    diffs: Diffs,
    requests: RequestsHost,
    proposals: ProposalsHost,
    panel: PanelScroll,
    review: ReviewHost,
    overlay: Overlay,
    apps: AppsMenu,
    heading: AgentHeading,
    pub(crate) thread: OrchestratorThread,
    picker: PickerMenu,
    /// The composer exists only when it is enabled.
    chat: ChatSection,
    root: PathBuf,
    daemon: Option<Daemon>,
    tabs: Tabs,
    work_filter: Entity<InputState>,
    /// The level mapping's fields while it is being edited.
    levels_fields: Option<Vec<Entity<InputState>>>,
    context: ContextPanel,
    work_scroll: ScrollHandle,
    tab_actions: Arc<Mutex<Actions>>,
    composers: HashMap<String, ComposerHost>,
    diff_column: DiffColumn,
    drawers: Drawers,
    more: MoreMenu,
    top_menu: Option<(String, Result<TopMenu, String>)>,
    cleanup_armed: Option<(String, Instant)>,
    over: DiffOver,
    /// The key handler opens it.
    edit_request: Option<(usize, Option<usize>)>,
    diff_error: Option<(String, String)>,
    /// The diff it showed stays up.
    switch_error: Option<(String, String)>,
    /// The window title last set, so the platform is told only when it changes.
    title: String,
    /// Dropping a task stops its loop.
    follows: HashMap<String, Task<()>>,
}

fn first_link(sock: Option<&Path>) -> ServerLink {
    ServerLink::new(sock.map_or(Server::Disconnected, |_| Server::Connecting))
}

fn first_list_state(sock: Option<&Path>) -> ListState {
    sock.map_or_else(
        || {
            ListState::Failed(
                "No server: OB_GUI_SOCKET is unset, start the window with `overbridge gui`"
                    .to_owned(),
            )
        },
        |_| ListState::Loading,
    )
}

/// A stub window shows the same layout on every machine, and a test never reads the real one.
fn kept_layout(stub: bool, root: &Path) -> (Drawers, Saved) {
    let saved = if stub || cfg!(test) {
        Saved::default()
    } else {
        layout_file::load(root)
    };
    let drawers = Drawers {
        right: saved.right,
        idle: false,
        left: saved.left,
        bottom: saved.bottom,
        drag: Drag::Idle,
        unseen: false,
    };

    (drawers, saved)
}

fn listening_link(settings: &Settings, cx: &Context<'_, Shell>) -> Option<(Link, Task<()>)> {
    start_link(None, settings).map(|link| {
        let listening = listen(link.events.clone(), cx);
        (link, listening)
    })
}

fn chat_section(sock: Option<&Path>) -> ChatSection {
    sock.map_or_else(ChatSection::default, worker::load_chat)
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
        let (drawers, saved) = kept_layout(launch.stub.is_some(), &root);
        let mut terminals = Terminals::new(root.clone(), launch.theme.clone());
        let section = views_section(&launch.settings);
        terminals.configure(&section, launch.settings.sock.as_deref());
        let daemon = request_daemon(&launch.settings);
        let tab_actions = Arc::new(Mutex::new(Actions::new(root.clone(), daemon.clone())));
        let requests = RequestsHost::new(root.clone(), daemon.clone(), under_agent());
        let proposals = ProposalsHost::new(root.clone(), daemon.clone(), under_agent());
        let review = ReviewHost::new(root.clone(), daemon.clone());
        let list = listening_link(&launch.settings, cx);
        Self {
            needed: needed::Menu::default(),
            work_filter: Self::work_filter_field(window, cx),
            levels_fields: None,
            context: ContextPanel {
                filter: Self::top_filter_field(window, cx),
                fold: Fold::of(drawers.bottom.open),
            },
            work_scroll: ScrollHandle::new(),
            palette: None,
            recents: Vec::new(),
            list_state: first_list_state(launch.settings.sock.as_deref()),
            link: first_link(launch.settings.sock.as_deref()),
            heard: Rc::default(),
            running_apps: None,
            components: None,
            running: RunningScreen::default(),
            repos: ReposScreen::default(),
            list,
            started: launch.started,
            stub: launch.stub,
            cover: Cover::None,
            gallery_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            held_scroll: ScrollHandle::new(),
            pane_scrolls: PaneScrolls::default(),
            review_diff: ReviewDiff::default(),
            dialog: Dialog::Closed,
            shortcuts_scroll: ScrollHandle::new(),
            perf_widgets: perf_view::Widgets::new(Self::perf_filter_field(window, cx)),
            shortcuts_by_key: false,
            _theme_task: launch
                .theme_changes
                .map(|changes| watch_themes(changes, cx)),
            requests,
            proposals,
            panel: PanelScroll::default(),
            review,
            overlay: Overlay::None,
            apps: AppsMenu::default(),
            heading: AgentHeading::default(),
            thread: OrchestratorThread::default(),
            chat: chat_section(launch.settings.sock.as_deref()),
            composers: HashMap::new(),
            diffs: capped_diffs(&root, &launch.theme, daemon.clone(), section.pane_cap),
            actions: Actions::new(root.clone(), daemon.clone()),
            diff_column: DiffColumn::new(saved),
            drawers,
            root,
            daemon,
            tabs: Tabs::default(),
            tab_actions,
            more: MoreMenu::default(),
            picker: PickerMenu::default(),
            top_menu: None,
            cleanup_armed: None,
            over: DiffOver::default(),
            window: window.window_handle(),
            edit_request: None,
            diff_error: None,
            switch_error: None,
            title: String::new(),
            follows: HashMap::new(),
            options: launch.options,
            theme: launch.theme,
            controller,
            settings: launch.settings,
            section,
            merges: Merges::default(),
            removals: Removals::default(),
            notice: None,
            errors: ErrorLog::default(),
            focus,
            reported: false,
            stats: FrameStats::default(),
            bench: None,
            top: None,
            parked: None,
            attached: None,
            top_focused: false,
            shells: HashSet::new(),
            editors: HashMap::new(),
            terminals,
            replaced: None,
            reviving: None,
        }
    }

    fn kind_of(&self, workspace: &str) -> PaneKind {
        let beside = split_view::split_sides(self).is_some_and(|sides| sides.shows(Content::Shell));
        if self.shells.contains(workspace) && !beside {
            PaneKind::Shell
        } else {
            PaneKind::Claude
        }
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
        if !self.shells.remove(&workspace) {
            self.shells.insert(workspace);
        }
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
        let id = self.terminals.open_editor(workspace, (file, line), cx);
        if let Some(message) = self.terminals.take_failure(&id) {
            self.report(format!(
                "Editor {} did not start: {message}",
                file.display()
            ));
            return false;
        }
        let stack = self.editors.entry(workspace.to_owned()).or_default();
        if !stack.contains(&id) {
            stack.push(id);
        }
        split_view::make_room_for_editor(self, cx);
        self.focus_tab(window, cx);
        true
    }

    /// The diff comes back reloaded when the editor exits.
    fn edit_from_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((file, line)) = self.edit_request.take() else {
            return;
        };
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.over.back.contains_key(&workspace) {
            self.notice = Some("Close the open editor first".to_owned());
            return;
        }
        let Some(path) = self.diffs.file_path(&workspace, file) else {
            return;
        };
        let line = line.and_then(|number| u32::try_from(number).ok());
        let back = DiffReturn {
            pane: self.placement(&workspace) == Placement::Full,
            full: self.over.full.take().is_some(),
        };
        self.diff_column.close_full(&workspace);
        if self.start_editor(&workspace, (&path, line), window, cx) {
            self.overlay = Overlay::None;
            self.over.back.insert(workspace, back);
        } else {
            if back.pane {
                self.diff_column.open_full(&workspace);
            }
            if back.full {
                self.over.full = Some(workspace);
            }
        }
    }

    fn close_finished_editor(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let Some(id) = self
            .editors
            .get(&workspace)
            .and_then(|stack| stack.last())
            .cloned()
        else {
            return;
        };
        if self.terminals.is_over(&id) {
            self.terminals.close(&id);
            if let Some(stack) = self.editors.get_mut(&workspace) {
                stack.pop();
            }
            self.diff_column.read = None;
            let back = self.over.back.remove(&workspace);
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
        self.diff_error = None;
        self.switch_error = None;
        self.start_open(workspace.to_owned(), Opening::Editor, cx);
        self.diff_column.open_full(workspace);
        window.focus(&self.focus, cx);
    }

    /// Shows the pane at once and reads its files off the UI thread.
    fn start_open(&mut self, ws: String, from: Opening, cx: &Context<'_, Self>) {
        self.diffs.ensure(&ws);
        // A pick still loading is what the pane opens on.
        let (loader, file) = self.over.switches.get(&ws).map_or_else(
            || (self.diffs.loader(&ws), None),
            |switch| (switch.loader.clone(), switch.then.file.clone()),
        );
        let then = Then {
            file,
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
        let keyboard = focused && self.focus.is_focused(window);
        match from {
            Opening::Toggle => self.diff_error = Some((ws, message)),
            Opening::Cover => {
                if self.over.full.take_if(|full| *full == ws).is_some() && keyboard {
                    self.focus_pane(window, cx);
                }
                self.report(format!("{ws}: {message}"));
            }
            Opening::Editor => {
                if focused {
                    self.diff_column.close_full(&ws);
                }
                if self.over.full.take_if(|full| *full == ws).is_some() {
                    self.report(format!("{ws}: {message}"));
                }
                self.diff_error = Some((ws, message));
                if keyboard {
                    self.focus_pane(window, cx);
                }
            }
        }
    }

    /// The server says something changed, maybe a new agent under a pane whose own has exited. One check is in flight,
    /// and a change during it asks for one more.
    fn revive_agent(&mut self, cx: &Context<'_, Self>) {
        if let Some(again) = &mut self.reviving {
            *again = true;
            return;
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let Some(check) = self.terminals.replacement_check(&workspace) else {
            return;
        };
        self.reviving = Some(false);
        cx.spawn(async move |this, cx| {
            let running = cx.background_executor().spawn(async move { check() }).await;
            this.update(cx, |shell, cx| shell.finish_revive(&workspace, running, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn finish_revive(&mut self, workspace: &str, running: bool, cx: &mut Context<'_, Self>) {
        let again = self.reviving.take() == Some(true);
        if running {
            let id = session_id(workspace, PaneKind::Claude);
            let focus = self.terminals.focus_handle(&id, cx);
            if self.terminals.replace_agent(workspace, cx) {
                self.replaced = focus;
                cx.notify();
            }
        } else if again {
            self.revive_agent(cx);
        }
    }

    fn session_of(&mut self, workspace: &str, cx: &mut App) -> Option<String> {
        if split_view::editor_on_screen(self, workspace)
            && let Some(id) = self.editors.get(workspace).and_then(|stack| stack.last())
        {
            return Some(id.clone());
        }
        let kind = split_view::tab_kind(self, workspace)?;
        self.terminals.ensure(workspace, kind, cx);
        Some(session_id(workspace, kind))
    }

    fn resume_in_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !split_view::focus_shell_side(self, window, cx) {
            if split_view::split_sides(self).is_none_or(|sides| sides.shows(Content::Claude)) {
                self.shells.insert(workspace.clone());
            }
            self.reveal_agent();
            self.focus_tab(window, cx);
        }
        if let Err(message) = self.terminals.resume_in_shell(&workspace) {
            log::warn!("resume {workspace}: {message}");
        }
    }

    fn toggle_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_turns(false);
        let editing = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|workspace| self.over.back.contains_key(workspace));
        if editing || split_view::diff_chord_on_sides(self, window, cx) {
            return;
        }
        self.flip_diff(cx);
        if self.diff_workspace().is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    /// The right side alone fills the split. Anything over the pane brings both sides back until it
    /// closes.
    fn right_only(&self, ws: &str) -> bool {
        self.overlay == Overlay::None
            && self.diff_column.split.shows == Shows::Right
            && self.placement(ws) == Placement::Column
    }

    /// Whether the diff is the only side on screen.
    fn diff_alone(&self, ws: &str) -> bool {
        self.overlay == Overlay::None
            && matches!(
                split_view::drawn_sides(self, ws).as_slice(),
                [side] if self.diff_column.sides.of(*side) == Content::Diff
            )
    }

    /// The side that holds the More menu and names the workspace.
    fn agent_side(&self) -> Side {
        self.diff_column
            .sides
            .side_of(Content::Claude)
            .unwrap_or(Side::Left)
    }

    fn splittable(&self) -> Option<String> {
        self.controller
            .workspaces()
            .focused()
            .filter(|_| !self.overlay.covers() && self.diff_column.width() == Width::Wide)
            .map(str::to_owned)
    }

    fn show_sides(&mut self, shows: Shows, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.splittable() else {
            return;
        };
        self.focus_top(false);
        self.focus_turns(false);
        self.overlay = Overlay::None;
        self.diff_column.split.shows = shows;
        match self.diff_column.sides.side_of(Content::Diff) {
            Some(diff) if !shows.includes(diff) => self.diff_column.blur(),
            Some(diff) if shows == Shows::only(diff) => self.diff_column.focus(&workspace),
            Some(_) | None => {}
        }
        if self.diff_workspace().is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn toggle_agent(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let side = self.agent_side();
        let other = match side {
            Side::Left => Side::Right,
            Side::Right => Side::Left,
        };
        if self.diff_column.split.shows.includes(side) {
            self.show_sides(Shows::only(other), window, cx);
        } else {
            self.diff_column.blur();
            self.show_sides(Shows::Both, window, cx);
        }
    }

    /// Maximizes the side with the keyboard, else the agent's.
    fn zoom_side(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let shows = if self.diff_column.split.shows == Shows::Both {
            Shows::only(self.typing_side(window, cx))
        } else {
            Shows::Both
        };
        self.show_sides(shows, window, cx);
    }

    fn typing_side(&self, window: &Window, cx: &App) -> Side {
        let sides = self.diff_column.sides;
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
            .and_then(|id| self.terminals.focus_handle(&id, cx))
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
        if self.diff_column.split.shows == Shows::Both || self.splittable().is_none() {
            return;
        }
        let shown = split_view::sessions_shown(self, &workspace);
        let editor = self.editors.get(&workspace).and_then(|stack| stack.last());
        let hidden: Vec<String> = [
            session_id(&workspace, self.kind_of(&workspace)),
            session_id(&workspace, PaneKind::Shell),
        ]
        .into_iter()
        .chain(editor.cloned())
        .filter(|id| !shown.contains(id))
        .collect();
        let typing = hidden.iter().any(|id| {
            self.terminals
                .focus_handle(id, cx)
                .is_some_and(|handle| handle.is_focused(window))
        });
        if typing {
            self.focus_tab(window, cx);
        }
    }

    /// For what draws on the agent's side.
    fn reveal_agent(&mut self) {
        let side = self.agent_side();
        if !self.diff_column.split.shows.includes(side) {
            self.diff_column.reveal(side);
            self.diff_column.blur();
        }
    }

    /// A failed load stays as the pane's message.
    fn flip_diff(&mut self, cx: &Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.diff_error = None;
        self.switch_error = None;
        let before = self.placement(&workspace);
        if self.overlay.is_panel() {
            self.overlay = Overlay::None;
            if before == Placement::Column {
                self.diff_column.focus(&workspace);
                return;
            }
        }
        self.diff_column
            .toggle(&workspace, self.diff_column.width());
        let after = self.placement(&workspace);
        if before != after && after == Placement::Full {
            self.start_open(workspace, Opening::Toggle, cx);
        }
    }

    fn placement(&self, workspace: &str) -> Placement {
        self.diff_column.shown(workspace, self.diff_column.width())
    }

    fn diff_workspace(&self) -> Option<String> {
        let workspace = self.controller.workspaces().focused()?;
        let drawn = split_view::split_sides(self).is_none_or(|sides| sides.shows(Content::Diff))
            || self.over.peek.state.open(workspace).is_some();
        ((drawn
            && self
                .diff_column
                .has_keyboard(workspace, self.diff_column.width()))
            || self.full_diff() == Some(workspace))
        .then(|| workspace.to_owned())
    }

    fn full_diff(&self) -> Option<&str> {
        let focused = self.controller.workspaces().focused();
        self.over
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
        self.over.full = None;
        self.focus_pane(window, cx);
    }

    fn open_full_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.cover_with_diff(workspace, cx) {
            window.focus(&self.focus, cx);
        }
    }

    /// False when the full diff did not open.
    fn cover_with_diff(&mut self, workspace: String, cx: &Context<'_, Self>) -> bool {
        if self.over.back.contains_key(&workspace) {
            return false;
        }
        if self.placement(&workspace) == Placement::Hidden {
            self.start_open(workspace.clone(), Opening::Cover, cx);
        }
        self.switch_error = None;
        self.diff_error = None;
        self.cover = Cover::None;
        self.over.full = Some(workspace);
        true
    }

    fn leave_full_diff(&mut self, event: &KeyDownEvent) {
        if !is_full_diff(event)
            && (screens::of_key(&event.keystroke).is_some()
                || CHORDS.iter().any(|chord| (chord.matches)(event)))
        {
            self.over.full = None;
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
                || self.over.peek.state.open(workspace).is_some()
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
        else {
            self.diff_column.read = None;
            return;
        };
        if self.diff_column.read.as_ref() == Some(&workspace) {
            return;
        }
        self.diff_column.read = Some(workspace.clone());
        self.diffs.ensure(&workspace);
        self.reload_diff(workspace, cx);
    }

    /// The terminal about to be drawn may have been dropped by the cap. A slot that failed is left to the paths that
    /// retry it, so a frame never does.
    fn attach_visible_terminal(&mut self, cx: &mut Context<'_, Self>) {
        match self.overlay {
            Overlay::Tab(Tab::Orchestrator) => {
                if !self.terminals.has(&Terminals::orchestrator_id()) {
                    self.terminals.ensure_orchestrator(self.daemon.as_ref(), cx);
                }
                return;
            }
            Overlay::Composer
                if self
                    .controller
                    .workspaces()
                    .focused()
                    .is_some_and(|ws| self.composers.contains_key(ws)) =>
            {
                return;
            }
            Overlay::Review | Overlay::Tab(_) => return,
            Overlay::None | Overlay::Composer | Overlay::Requests | Overlay::Proposals => {}
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.terminals
            .show(split_view::sessions_shown(self, &workspace));
        let kinds = split_view::terminals_shown(self, &workspace);
        if kinds.is_empty() {
            return;
        }
        // A move retries a failed attach; a frame on the same workspace does not.
        let moved = self.attached.as_ref() != Some(&workspace);
        for kind in kinds {
            if moved || !self.terminals.has(&session_id(&workspace, kind)) {
                self.terminals.ensure(&workspace, kind, cx);
            }
        }
        self.attached = Some(workspace);
    }

    /// A full pane left open on a workspace whose diff the cap dropped.
    fn reopen_evicted_diff(&mut self, cx: &Context<'_, Self>) {
        let Some(workspace) = self.diff_on_screen().filter(|workspace| {
            self.placement(workspace) == Placement::Full && !self.diffs.has(workspace)
        }) else {
            return;
        };
        self.diffs.ensure(&workspace);
        self.reload_diff(workspace, cx);
    }

    fn reload_diff(&mut self, workspace: String, cx: &Context<'_, Self>) {
        if !self.diff_column.begin_load(&workspace) {
            return;
        }
        let source = self.diffs.loader(&workspace);
        self.diff_column.run(cx.spawn(async move |this, cx| {
            let loaded = load_task(Some(source), cx).await;
            show_loaded(&this, &workspace, loaded, cx);
            this.update(cx, |shell, cx| shell.finish_load(workspace, cx))
                .unwrap_or_default();
        }));
    }

    fn finish_load(&mut self, workspace: String, cx: &Context<'_, Self>) {
        if self.diff_column.end_load() {
            self.reload_diff(workspace, cx);
        }
    }

    fn diff_key(&mut self, workspace: &str, key: &Key, cx: &Context<'_, Self>) -> DiffKey {
        let Some(pane) = self.diffs.get(workspace) else {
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
        let Some(pane) = self.diffs.get(workspace) else {
            return false;
        };
        let mut full = false;
        for effect in pane.take_effects() {
            match effect {
                Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Effect::Edit { file, line } => self.edit_request = Some((file, line)),
                Effect::Patch { action, patch } => {
                    self.apply_patch(workspace, action, &patch, cx);
                }
                Effect::Scope(scope) => self.switch_scope(workspace, scope, cx),
                Effect::Turn(at) => {
                    let loader = self.diffs.switch_loader(workspace, Scope::Turn, Some(at));
                    self.start_switch(workspace.to_owned(), loader, Then::default(), cx);
                }
                Effect::Follow => self.set_follow(workspace, cx),
                Effect::FullDiff => full = true,
                Effect::Send(text) => self.send_comments(workspace, &text, cx),
                Effect::ThreadReply { .. } | Effect::ThreadResolve { .. } | Effect::None => {}
            }
        }
        full
    }

    fn send_comments(&mut self, workspace: &str, text: &str, cx: &Context<'_, Self>) {
        self.switch_error = None;
        let pending = match self.diffs.prepare_send(workspace, text) {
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
        self.diffs.sent(workspace, reply.is_ok());
        if let Err(message) = reply {
            self.switch_error = Some((workspace.to_owned(), message));
        }
    }

    fn switch_scope(&mut self, workspace: &str, scope: Scope, cx: &Context<'_, Self>) {
        let loader = self.diffs.switch_loader(workspace, scope, None);
        self.start_switch(workspace.to_owned(), loader, Then::default(), cx);
    }

    /// Reads off the UI thread and then shows it. A newer switch of the workspace drops this one.
    fn start_switch(&mut self, ws: String, loader: Loader, then: Then, cx: &Context<'_, Self>) {
        let then = Then {
            opening: then
                .opening
                .or_else(|| self.over.switches.get(&ws)?.then.opening),
            ..then
        };
        if let Some(pane) = self.diffs.get(&ws) {
            pane.expect_scope(Some(loader.scope()));
        }
        let (read, name) = (loader.clone(), ws.clone());
        let window = self.window;
        let task = cx.spawn(async move |this, cx| {
            let read = load_task(Some(read), cx).await;
            land(window, &this, (name, read), cx);
        });
        let switch = Switch {
            loader,
            then,
            _task: task,
        };
        self.over.switches.insert(ws, switch);
    }

    fn apply_patch(
        &mut self,
        workspace: &str,
        action: PatchAction,
        patch: &str,
        cx: &Context<'_, Self>,
    ) {
        self.switch_error = None;
        self.diff_error = None;
        let job = match self.diffs.prepare_patch(workspace, action, patch) {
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
        let left = self.diffs.left_scope(&ws, &patched);
        if let Err(message) = self.diffs.patched(&ws, patched) {
            self.report(format!("{ws}: {message}"));
        }
        let pending = self.drop_switch(&ws);
        let stale = self.diff_column.loading(&ws) || (left && pending.is_none());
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
        self.over
            .switches
            .get(ws)
            .is_some_and(|switch| switch.then.opening.is_some())
    }

    fn drop_switch(&mut self, ws: &str) -> Option<Switch> {
        if let Some(pane) = self.diffs.get(ws) {
            pane.expect_scope(None);
        }
        self.over.switches.remove(ws)
    }

    /// Redraws only on a change.
    fn follow_loaded(
        &mut self,
        workspace: &str,
        loaded: Result<Loaded, String>,
        cx: &mut Context<'_, Self>,
    ) {
        if self.placement(workspace) == Placement::Hidden && self.full_diff() != Some(workspace) {
            return;
        }
        if self.over.peek.state.open(workspace).is_some()
            && self
                .diffs
                .get(workspace)
                .is_some_and(|pane| pane.following())
        {
            return;
        }
        let changed = match loaded {
            Ok(loaded) => {
                let recovered = self
                    .diff_error
                    .take_if(|(failed, _)| failed == workspace)
                    .is_some();
                let cleared = self
                    .switch_error
                    .take_if(|(failed, _)| failed == workspace)
                    .is_some();
                self.diffs.install(workspace, loaded) || cleared || recovered
            }
            Err(message) => {
                self.diff_column.load_failed(workspace);
                self.diff_error = Some((workspace.to_owned(), message));
                true
            }
        };
        if changed {
            cx.notify();
        }
    }

    /// None once the pane is gone or no longer follows.
    fn follow_source(&mut self, workspace: &str) -> Option<Loader> {
        let following = self.diffs.get(workspace)?.following();
        following.then(|| self.diffs.loader(workspace))
    }

    /// As the pane's follow mode says.
    fn set_follow(&mut self, workspace: &str, cx: &Context<'_, Self>) {
        let Some(interval) = self
            .diffs
            .get(workspace)
            .filter(|pane| pane.following())
            .map(|pane| pane.follow_interval())
        else {
            self.follows.remove(workspace);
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
        self.follows.insert(workspace.to_owned(), task);
    }

    const fn open_tab(&self) -> Option<Tab> {
        match self.overlay {
            Overlay::Requests => Some(Tab::Requests),
            Overlay::Tab(tab) => Some(tab),
            Overlay::None | Overlay::Proposals | Overlay::Review | Overlay::Composer => None,
        }
    }

    /// Starts its session on first use.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.focus_overlay(window, cx);
            return;
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            window.focus(&self.focus, cx);
            return;
        };
        if self.diff_alone(&workspace) {
            self.diff_column.focus(&workspace);
            window.focus(&self.focus, cx);
            return;
        }
        let Some(id) = self.session_of(&workspace, cx) else {
            window.focus(&self.focus, cx);
            return;
        };
        if let Some(handle) = self.terminals.focus_handle(&id, cx) {
            window.focus(&handle, cx);
        }
    }

    /// The tab's terminal takes it only when no overlay, diff or side pane has it.
    fn focus_pane(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_overlay(window, cx);
        if self.overlay == Overlay::None
            && self.diff_workspace().is_none()
            && !self.top_focused
            && !self.turns_focused()
        {
            self.focus_tab(window, cx);
        }
    }

    /// Unless it is already the one shown.
    fn sync_top(&mut self, cx: &Context<'_, Self>) {
        self.sync_screen();
        let Some(ws) = self.controller.panel_workspace().map(str::to_owned) else {
            if self.controller.workspaces().focused().is_none() {
                self.top = None;
                self.parked = None;
            } else if self.top.is_some() {
                self.focus_top(false);
                self.focus_turns(false);
                self.close_peek();
                self.parked = self.top.take();
            }
            self.top_focused = false;
            return;
        };
        if let Some(parked) = self.parked.take()
            && parked.host.ws() == ws
        {
            self.top = Some(parked);
        }
        if self.top.as_ref().is_some_and(|top| top.host.ws() == ws) {
            return;
        }
        self.select_in_panels();
        let link = start_link(Some(&ws), &self.settings);
        let mut host = TopHost::new(&ws, link.as_ref().map(|link| link.commands.clone()));
        host.set_down(self.link.down());
        let listen = link.as_ref().map(|link| listen(link.events.clone(), cx));
        self.top = Some(TopState {
            host,
            turns: TurnsHost::new(&ws),
            drawer: if self.drawers.left.open {
                Drawer::Open
            } else {
                Drawer::Shut
            },
            scroll: ScrollHandle::new(),
            turns_scroll: ScrollHandle::new(),
            turns_shown: None,
            shown: None,
            details_open: false,
            over_details: false,
            indicators: indicators::Watch::default(),
            checks_open: false,
            log: None,
            link,
            _listen: listen,
        });
        self.focus_top(false);
    }

    fn focus_top(&mut self, focused: bool) {
        self.top_focused = focused;
        if focused {
            self.focus_turns(false);
            self.diff_column.blur();
        }
        if let Some(top) = self.top.as_mut() {
            top.host.focus_changed(focused);
        }
    }

    fn toggle_top(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top.is_none() {
            return;
        }
        if self.top_focused {
            self.focus_top(false);
            self.focus_tab(window, cx);
        } else {
            self.context.fold = Fold::Open;
            self.focus_top(true);
            window.focus(&self.focus, cx);
        }
    }

    fn turns_focused(&self) -> bool {
        self.top
            .as_ref()
            .is_some_and(|top| top.drawer == Drawer::Focused)
    }

    fn focus_turns(&mut self, focused: bool) {
        if focused {
            self.diff_column.blur();
        }
        if let Some(top) = self.top.as_mut() {
            top.drawer = top.drawer.with_focus(focused);
        }
    }

    fn toggle_turns(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top.is_none() {
            return;
        }
        self.leave_orchestrator();
        self.focus_top(false);
        let Some(next) = self.top.as_ref().map(|top| top.drawer.toggled()) else {
            return;
        };
        let shut = next == Drawer::Shut;
        if !shut {
            self.focus_turns(true);
        }
        if let Some(top) = self.top.as_mut() {
            top.drawer = next;
        }
        if shut {
            self.focus_pane(window, cx);
        } else {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn click_turns(&mut self, line: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(top) = self.top.as_mut() else {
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
        let Some(top) = self.top.as_mut() else {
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
                self.show_turn_diff(&target.ws, target.turn_at, Some(file), cx);
                window.focus(&self.focus, cx);
            }
            TurnsIntent::Turn { ws, turn_at } => {
                self.focus_turns(false);
                self.show_turn_diff(&ws, turn_at, None, cx);
                window.focus(&self.focus, cx);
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
                if self.terminals.has_file(&target.ws, &path) {
                    self.edit_path(&target.ws, (&path, None), window, cx);
                } else {
                    self.report(format!("{} no longer exists", path.display()));
                    cx.notify();
                }
            }
            TurnsIntent::ToggleEverything => {
                if let Some(ws) = self.diff_on_screen() {
                    let everything = self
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
            TurnsIntent::Close => {
                if let Some(top) = self.top.as_mut() {
                    top.drawer = Drawer::Shut;
                }
                self.focus_pane(window, cx);
            }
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
        if self.overlay.is_panel() || self.diff_on_screen().as_deref() != Some(ws) {
            return;
        }
        self.diffs.ensure(ws);
        let Some(loader) = self.diffs.turn_loader(ws, turn_at) else {
            if let Some(file) = file
                && let Err(message) = self.diffs.goto(ws, file)
            {
                self.switch_error = Some((ws.to_owned(), message));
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
        let Some(read) = read.filter(|_| self.diffs.has(&ws)) else {
            return;
        };
        let file = then
            .file
            .as_ref()
            .map(|(repo, path)| (repo.as_str(), path.as_str()));
        let shown =
            read.and_then(|loaded| self.diffs.show_read(&ws, loaded, file, opening.is_some()));
        match (shown, opening) {
            (Ok(()), _) => drop(self.switch_error.take_if(|(failed, _)| *failed == ws)),
            (Err(message), Some(from)) => self.open_failed(from, (ws, message), window, cx),
            (Err(message), None) => self.switch_error = Some((ws, message)),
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
        self.drop_step(ws);
        if self.overlay.is_panel() {
            self.overlay = Overlay::None;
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
        if self.diff_on_screen().as_deref() == Some(ws) {
            self.diff_column.focus(ws);
            self.diffs.ensure(ws);
            let loader = self.diffs.switch_loader(ws, Scope::Turn, Some(turn_at));
            let file = file.map(|(repo, path)| (repo.to_owned(), path.to_owned()));
            let then = Then {
                file,
                ..Then::default()
            };
            self.start_switch(ws.to_owned(), loader, then, cx);
        }
    }

    fn toggle_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<'_, Self>) {
        let target = if tab == Tab::Requests {
            Overlay::Requests
        } else {
            Overlay::Tab(tab)
        };
        if self.overlay == target && !self.panel_idle() {
            self.overlay = Overlay::None;
            self.focus_tab(window, cx);
            return;
        }
        self.overlay = target;
        self.repos.marked = None;
        self.running.model.opened();
        window.focus(&self.focus, cx);
        if tab == Tab::Orchestrator {
            self.thread.show_terminal(false);
            self.controller.release();
            self.terminals.ensure_orchestrator(self.daemon.as_ref(), cx);
            self.focus_overlay(window, cx);
        } else if tab == Tab::Requests {
            self.take_panel_keyboard();
            Self::run_job(self.requests.reader(), cx);
        } else {
            self.read_tab(tab, cx);
        }
    }

    fn focus_overlay(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.overlay == Overlay::Tab(Tab::Orchestrator)
            && !self.thread_shown()
            && let Some(handle) = self
                .terminals
                .focus_handle(&Terminals::orchestrator_id(), cx)
        {
            window.focus(&handle, cx);
        } else {
            window.focus(&self.focus, cx);
        }
    }

    const fn thread_shown(&self) -> bool {
        self.chat.enabled && self.thread.shown()
    }

    fn root_prompted(&self) -> bool {
        self.overlay == Overlay::Tab(Tab::Orchestrator) && self.thread_shown()
    }

    fn root_composer(&mut self) -> &mut ComposerHost {
        self.composers
            .entry(ORCHESTRATOR.to_owned())
            .or_insert_with(|| {
                ComposerHost::new(
                    &self.chat,
                    ORCHESTRATOR,
                    self.root.clone(),
                    self.daemon.clone(),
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
        if self.cover != Cover::None {
            return true;
        }
        if enter && key.modifiers == Modifiers::NONE && self.root_composer().is_blank() {
            self.switch_thread(true, window, cx);
            return true;
        }
        self.root_composer();

        self.host_key(ORCHESTRATOR, key, text, cx)
    }

    fn thread_read(&mut self, body: Result<String, FetchError>) -> bool {
        let had = self.thread.has_thread();
        let changed = self.thread.apply(body.map_err(|error| error.to_string()));
        if !had && self.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.thread.show_terminal(true);
        }

        self.chat.enabled && changed
    }

    fn switch_thread(&mut self, terminal: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.thread.show_terminal(terminal);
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
        if !self.root_prompted()
            || self.cover != Cover::None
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
        let terminals = &self.terminals;
        match self
            .thread
            .choose(number, |keys| terminals.type_into(&id, keys))
        {
            Answering::Ignored => return false,
            Answering::Failed => self.report(NO_ORCHESTRATOR),
            Answering::Answered => self.notice = None,
            Answering::Typing => {
                self.notice = None;
                self.switch_thread(true, window, cx);
            }
        }
        cx.notify();

        true
    }

    fn leave_orchestrator(&mut self) {
        if self.overlay == Overlay::Tab(Tab::Orchestrator) {
            self.overlay = Overlay::None;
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
        let reader = Reader::new(view, self.daemon.clone());
        cx.spawn(async move |this, cx| {
            let (key, body) = cx
                .background_executor()
                .spawn(async move { reader.run() })
                .await;
            this.update(cx, |shell, cx| {
                shell.tab_read(&key, body, cx);
                shell.finish_read(&key, cx);
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn finish_read(&self, key: &ViewKey, cx: &Context<'_, Self>) {
        let peeked = self.peeked_view().as_ref() == Some(key);
        if self.tabs.gates.finish(key) && (peeked || self.tabs.wants(key, self.open_tab())) {
            self.read_view(key.clone(), cx);
        }
    }

    fn count_running(&mut self, body: &Result<String, FetchError>) -> bool {
        let running = body
            .as_ref()
            .ok()
            .and_then(|text| status_bar::running_apps(text));

        std::mem::replace(&mut self.running_apps, running) != running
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
        let changed = self.apps.apply(key, body);
        let focused = self.controller.workspaces().focused();
        let headed = *key == ViewKey::Procs
            && match body {
                Ok(text) => self.heading.apply(text, focused),
                Err(_) => self.heading.forget(focused),
            };
        let open = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|ws| self.apps.is_open(ws));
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
        let down = self.daemon.as_ref().is_none_or(Daemon::is_down);

        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            f32::from(viewport.height),
            self.section.list_width,
            self.section.top_height,
            self.controller.column_shown(),
        );
        let place = running_panel(f32::from(viewport.width), sizes.sidebar);

        running_view::screen(&self.running, down, place, &self.theme, &on_intent).into_any_element()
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
                self.press_app(&row, cx);
            }
            running::Intent::Restart(row) => {
                self.running.model.pressed(&row);
                let call = row.restart_call();
                self.send_app(call, Some(("Restart", *row)), cx);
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
                    self.press_app(&row, cx);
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
        if (self.top.as_mut()).is_some_and(|top| top.indicators.read(key, &body)) {
            if let Err(why) = &body {
                self.report(why.to_string());
            }
            cx.notify();
        }
        if *key == ViewKey::Prs(PrKind::Reviews) {
            self.review_diff.stale();
            self.tabs.held().stale();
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
        let apps = self.apps_read(key, &body, cx);
        if *key == ViewKey::Apps {
            self.tail_log(cx);
        }
        let changed = self.tabs.apply(key, body)
            && (*key != ViewKey::Procs || self.open_tab() == Some(Tab::Perf));
        if *key == ViewKey::Finished {
            self.read_picked_summary(cx);
        }
        if changed || suggested || apps || heads {
            cx.notify();
        }
    }

    /// A newly picked finished workspace has no summary yet.
    fn read_picked_summary(&self, cx: &Context<'_, Self>) {
        if self.open_tab() == Some(Tab::Finished)
            && let Some(view) = self.tabs.finished_shown().unread()
        {
            self.read_view(view, cx);
        }
    }

    fn pick_finished(&mut self, ws: &str, cx: &mut Context<'_, Self>) {
        if self.tabs.finished_pane().select(ws) {
            self.read_picked_summary(cx);
            cx.notify();
        }
    }

    fn armada_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let on: armada_screen::OnArmada = Rc::new(move |input, window, cx| {
            shell
                .update(cx, |shell, cx| shell.on_armada(input, window, cx))
                .unwrap_or_default();
        });
        let down = self.daemon.as_ref().is_none_or(Daemon::is_down);

        armada_screen::screen(
            self.tabs.armada_shown(),
            down,
            &self.theme,
            &Self::graph_sender(cx),
            &on,
        )
    }

    fn on_armada(&mut self, input: ArmadaInput, window: &mut Window, cx: &mut Context<'_, Self>) {
        let pane = self.tabs.armada();
        match input {
            ArmadaInput::Select(name) => pane.select(&name),
            ArmadaInput::TogglePause => pane.toggle_pause(),
            ArmadaInput::Retry(item) => pane.retry(&item),
            ArmadaInput::Item(index) => pane.open_item(index),
            ArmadaInput::Url(url) => pane.open(Goto::Url(url)),
            ArmadaInput::ToggleLanded => pane.toggle_landed(),
            ArmadaInput::Orchestrator => self.show(Screen::Orchestrator, window, cx),
        }
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        if let Some(goto) = self.tabs.take_open() {
            self.follow(goto, window, cx);
        }
        cx.notify();
    }

    /// A click on a sidebar head shows that armada; on one already shown and open it folds it.
    fn pick_armada(&mut self, name: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let shown = self.open_tab() == Some(Tab::Armada)
            && self.tabs.armada_shown().selected() == Some(name);
        if shown || !self.controller.armada_open(name) {
            self.controller.toggle_armada(name);
        }
        self.tabs.armada().select(name);
        self.show(Screen::Armada, window, cx);
        cx.notify();
    }

    fn finished_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let on_select: finished_view::OnSelect = Rc::new(move |ws, _, cx| {
            shell
                .update(cx, |shell, cx| shell.pick_finished(ws, cx))
                .unwrap_or_default();
        });

        finished_view::screen(
            self.tabs.finished_shown(),
            &self.pane_scrolls.finished,
            &self.theme,
            &on_select,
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
        self.cover = Cover::None;
        self.over.full = None;
        self.controller.turn_to(screen.screen);
        if screen.screen == Screen::Fleet {
            self.pick_fleet(None);
        }
        match screen.tab {
            Some(tab) if self.open_tab() != Some(tab) => self.toggle_tab(tab, window, cx),
            Some(tab) => {
                if tab == Tab::Orchestrator {
                    self.terminals.ensure_orchestrator(self.daemon.as_ref(), cx);
                }
                self.focus_overlay(window, cx);
            }
            None => {
                self.overlay = Overlay::None;
                self.focus_pane(window, cx);
            }
        }
        cx.notify();
    }

    fn go_to_repo(&mut self, repo: String, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(row) = SCREENS.iter().find(|row| row.screen == Screen::Repos) else {
            return;
        };
        self.show_screen(row, window, cx);
        let mains = &self.controller.workspaces().server().mains;
        self.repos
            .scroll
            .scroll_to_item(repos_view::row_of(mains, &repo));
        self.repos.marked = Some(repo);
    }

    fn pick_screen(&mut self, index: usize, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(screen) = SCREENS.get(index) {
            self.show_screen(screen, window, cx);
        }
    }

    fn toggle_shortcuts(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.cover == Cover::Shortcuts {
            self.cover = Cover::None;
            if !self.shortcuts_by_key {
                self.focus_pane(window, cx);
            }
        } else {
            self.show_shortcuts();
            self.shortcuts_by_key = false;
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn show_shortcuts(&mut self) {
        self.cover = Cover::Shortcuts;
        self.shortcuts_scroll.set_offset(gpui::Point::default());
    }

    fn comment_workspace(&self) -> Option<String> {
        let uncovered = (self.panel_idle()
            || self.overlay == Overlay::None && self.open_tab().is_none())
            && self.cover == Cover::None
            && !self.top_focused
            && !self.turns_focused();
        let open = self.controller.prompt().is_none() && (self.full_diff().is_some() || uncovered);
        self.diff_workspace()
            .filter(|workspace| open && self.diffs.writing(workspace))
    }

    fn writing_reply(&self) -> bool {
        self.open_tab() == Some(Tab::Prs)
            && self.cover == Cover::None
            && self.controller.prompt().is_none()
            && self.review_diff.writing()
    }

    fn writing_question(&self) -> bool {
        self.open_tab() == Some(Tab::Prs)
            && self.cover == Cover::None
            && self.controller.prompt().is_none()
            && self.tabs.asking()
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
            self.review_diff.write(&key.name, text);
            return true;
        }
        let Some(workspace) = self.comment_workspace().filter(|_| !chord) else {
            return false;
        };
        if let Some(pane) = self.diffs.get(&workspace) {
            pane.write(&key.name, text);
        }
        true
    }

    /// True when a text field has the keyboard, so `?` is typed into it.
    fn typing(&self) -> bool {
        let filtering = self.top_focused && self.top.as_ref().is_some_and(|top| top.host.editing());
        let popup = self.controller.prompt().is_some()
            || (self.overlay == Overlay::Tab(Tab::Work) && self.tabs.prompting());
        let open: Vec<_> = [
            (popup, Field::Popup),
            (self.review.noting(), Field::Note),
            (self.proposals.writing(), Field::Change),
            (self.requests.writing(), Field::Denial),
            (filtering, Field::Filter),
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

        self.root_prompted() || is_typing(self.overlay, &open)
    }

    fn place(&self) -> Place {
        if self.full_diff().is_some() {
            return Place::Diff;
        }
        match self.overlay {
            Overlay::Composer => Place::Composer,
            Overlay::Review if self.review.reading() => Place::Chunks,
            Overlay::Review => Place::LocalReview,
            Overlay::Proposals => Place::Proposals,
            Overlay::Requests | Overlay::Tab(Tab::Requests) => Place::Requests,
            Overlay::Tab(Tab::Work) => Place::Work,
            Overlay::Tab(Tab::Prs) => Place::Reviews,
            Overlay::Tab(Tab::Perf) => Place::Perf,
            Overlay::Tab(Tab::Checks) => Place::Checks,
            Overlay::Tab(Tab::Running) => Place::Running,
            Overlay::Tab(Tab::Repos) => Place::Repos,
            Overlay::Tab(Tab::Finished) => Place::Finished,
            Overlay::Tab(Tab::Armada) => Place::Armada,
            Overlay::Tab(Tab::Orchestrator) => Place::Window,
            Overlay::None if self.turns_focused() => Place::Turns,
            Overlay::None if self.top_focused => Place::Top,
            Overlay::None if self.diff_workspace().is_some() => Place::Diff,
            Overlay::None => Place::List,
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
        if self.cover != Cover::Shortcuts {
            return false;
        }
        if screens::of_key(&event.keystroke).is_some()
            || CHORDS.iter().any(|chord| (chord.matches)(event))
        {
            self.cover = Cover::None;
            return false;
        }
        let step = match event.keystroke.key.as_str() {
            "j" | "down" => -SHEET_STEP,
            "k" | "up" => SHEET_STEP,
            _ => 0.0,
        };
        if step != 0.0 {
            let mut offset = self.shortcuts_scroll.offset();
            let deepest = -f32::from(self.shortcuts_scroll.max_offset().y);
            offset.y = px((f32::from(offset.y) + step).clamp(deepest, 0.0));
            self.shortcuts_scroll.set_offset(offset);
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
            Screen::Reviews => self.controller.review_count(),
            Screen::Work => self.tabs.work_total(),
            Screen::Running => self.running.model.count().unwrap_or_default(),
            Screen::Checks => self.tabs.check_total(),
            Screen::Armada => self.tabs.armada_shown().needs_you(),
            Screen::Orchestrator | Screen::Repos | Screen::Perf | Screen::Finished => 0,
        }
    }

    fn title_bar(&self, cx: &Context<'_, Self>) -> TitleBar {
        let items = SCREENS
            .iter()
            .map(|row| {
                let item = TabItem::new(row.label);
                match u32::try_from(self.screen_total(row.screen)).unwrap_or(u32::MAX) {
                    0 => item,
                    total => item.badge(total),
                }
            })
            .collect();
        let select = cx.entity().downgrade();
        let help = select.clone();
        let waiting = self.waiting_buttons(cx);
        let trailing = div()
            .flex()
            .flex_none()
            .gap(px(f32::from(space::S4)))
            .child(waiting)
            .child(self.needed_button(cx));

        TitleBar::new(items, self.active_screen(), &self.theme)
            .trailing(trailing)
            .on_screen(move |index, window, cx| {
                let _gone = select.update(cx, |shell, cx| shell.pick_screen(index, window, cx));
            })
            .on_help(move |_, window, cx| {
                let _gone = help.update(cx, |shell, cx| shell.toggle_shortcuts(window, cx));
            })
    }

    fn waiting_buttons(&self, cx: &Context<'_, Self>) -> Div {
        let row = div().flex().flex_none().gap(px(f32::from(space::S4)));
        let Some(ws) = self.controller.workspaces().focused() else {
            return row;
        };
        let buttons = [
            (
                "title-requests",
                "Requests",
                Overlay::Requests,
                self.requests.waiting_in(ws),
            ),
            (
                "title-proposals",
                "Proposals",
                Overlay::Proposals,
                self.proposals.waiting_in(ws),
            ),
        ];

        row.children(buttons.into_iter().filter(|(.., count)| *count > 0).map(
            |(id, label, overlay, count)| {
                Button::new(id, format!("{label} {count}"), &self.theme)
                    .on_click(Self::opens(overlay, cx))
            },
        ))
    }

    fn opens(
        overlay: Overlay,
        cx: &Context<'_, Self>,
    ) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
        let shell = cx.entity().downgrade();

        move |_, window, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.toggle_overlay(overlay, window, cx);
                cx.notify();
            });
        }
    }

    fn shortcuts_layer(&self, cx: &Context<'_, Self>) -> Option<Shortcuts> {
        (self.cover == Cover::Shortcuts).then(|| {
            let shell = cx.entity().downgrade();
            Shortcuts::new(
                &self.theme,
                self.place(),
                self.controller.leader_name(),
                &self.shortcuts_scroll,
            )
            .configured(crate::key_groups::configured(&self.tabs.bound_keys()))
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
        let unseen = self.drawers.unseen && self.overlay == overlay;
        self.focus_turns(false);
        if unseen {
            self.take_panel_keyboard();
            window.focus(&self.focus, cx);
            return;
        }
        match overlay {
            Overlay::Composer => self.toggle_composer(window, cx),
            Overlay::Review => self.toggle_review(window, cx),
            Overlay::Proposals => self.toggle_proposals(window, cx),
            Overlay::Requests => self.toggle_tab(Tab::Requests, window, cx),
            Overlay::Tab(tab) => self.toggle_tab(tab, window, cx),
            Overlay::None => {}
        }
    }

    fn finish_review(&mut self, done: review_host::Done, cx: &mut Context<'_, Self>) {
        for next in self.review.finish(done) {
            Self::run_review_job(next, cx);
        }
        cx.notify();
    }

    fn toggle_review(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlay = if self.overlay == Overlay::Review {
            Overlay::None
        } else {
            Overlay::Review
        };
        if self.overlay == Overlay::Review {
            window.focus(&self.focus, cx);
            Self::run_review_job(self.review.reader(), cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn run_review_job(job: review_host::Job, cx: &Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            this.update(cx, |shell, cx| shell.finish_review(done, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    /// True when the pane used it.
    fn review_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.measure_review();
        let (outcome, jobs) = self.review.key(key, text);
        for job in jobs {
            Self::run_review_job(job, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_review(window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    fn toggle_proposals(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlay = if self.overlay == Overlay::Proposals && !self.panel_idle() {
            Overlay::None
        } else {
            Overlay::Proposals
        };
        if self.overlay == Overlay::Proposals {
            window.focus(&self.focus, cx);
            self.take_panel_keyboard();
            Self::run_proposals_job(self.proposals.reader(), window, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn take_panel_keyboard(&mut self) {
        self.drawers.idle = false;
        self.focus_top(false);
        self.focus_turns(false);
        self.diff_column.blur();
        self.panel.anchor = None;
        self.select_in_panels();
    }

    fn select_in_panels(&mut self) {
        if let Some(ws) = self.controller.workspaces().focused() {
            self.requests.select_workspace(ws);
            self.proposals.select_workspace(ws);
        }
    }

    fn run_proposals_job(job: proposals_host::Job, window: &Window, cx: &Context<'_, Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            this.update_in(cx, |shell, window, cx| {
                shell.finish_proposals(done, window, cx);
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn workspaces_without_editor(&self) -> HashSet<String> {
        self.controller
            .workspaces()
            .cards()
            .iter()
            .filter(|card| self.editors.get(&card.ws).is_none_or(Vec::is_empty))
            .map(|card| card.ws.clone())
            .collect()
    }

    fn finish_proposals(
        &mut self,
        done: proposals_host::Done,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(edit) = self.proposals.finish(done) {
            self.edit_path(&edit.ws, (&edit.path, Some(edit.line)), window, cx);
        }
        cx.notify();
    }

    fn press_proposal(&mut self, name: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        self.proposals_key(&key, None, window, cx);
        cx.notify();
    }

    /// True when the pane used it.
    fn proposals_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.proposals
            .set_editable(self.workspaces_without_editor());
        let (outcome, job) = self.proposals.key(key, text);
        if let Some(job) = job {
            Self::run_proposals_job(job, window, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_proposals(window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    /// Nothing while the chat is off.
    fn toggle_composer(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !self.chat.enabled {
            return;
        }
        self.overlay = if self.overlay == Overlay::Composer {
            Overlay::None
        } else {
            Overlay::Composer
        };
        if self.overlay == Overlay::Composer {
            self.composers.entry(ws.clone()).or_insert_with(|| {
                ComposerHost::new(&self.chat, &ws, self.root.clone(), self.daemon.clone())
            });
            window.focus(&self.focus, cx);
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

    fn post_tab_call(&self, tab: Tab, call: ActionCall, cx: &Context<'_, Self>) {
        let actions = Arc::clone(&self.tab_actions);
        let reply = Reply::of(tab, &call);
        let saved_levels = call.action == Action::LevelMapping;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { actions::run_off_thread(&actions, &call) })
                .await;
            this.update(cx, |shell, cx| {
                shell.reread_mapped(saved_levels && result.is_ok(), cx);
                shell.tab_answered(reply, result);
                shell.reread_checks(cx);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }
    /// A saved level mapping closes its fields; the boards apply it only when they are read again.
    /// A failed save keeps what was typed.
    fn reread_mapped(&mut self, saved: bool, cx: &Context<'_, Self>) {
        if saved {
            self.levels_fields = None;
            self.refresh_worklist(true, cx);
        }
    }

    fn tab_answered(&mut self, reply: Reply, result: Result<String, String>) {
        match reply {
            Reply::Posted(tab) => self.tabs.posted(tab, result),
            Reply::Review(ws) => self.tabs.finished(&ws, &result),
            Reply::Bound => self.tabs.work().ran(result),
            Reply::Started { repo, id } => self.tabs.work().started(&repo, &id, result.map(drop)),
        }
    }

    fn start_ticket(&mut self, repo: &str, cx: &mut Context<'_, Self>) {
        self.tabs.work().start_in(repo);
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        cx.notify();
    }

    fn start_pick(&mut self, key: &str, repo: &str, cx: &mut Context<'_, Self>) {
        self.tabs.work().start_pick(key, repo);
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        cx.notify();
    }

    fn refresh_worklist(&mut self, force: bool, cx: &Context<'_, Self>) {
        let scope = self.tabs.work().chosen_scope();
        let daemon = self.daemon.clone().filter(|_| !self.link.down());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { post_refresh(daemon.as_ref(), scope, force) })
                .await;
            this.update(cx, |shell, cx| {
                shell.tabs.posted(Tab::Work, result.map(|()| String::new()));
                shell.read_tab(Tab::Work, cx);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    /// The head and the note stay in view; the body scrolls between them.
    /// Tells the pane how much of the chunk the last frame drew whole.
    fn measure_review(&mut self) {
        let (clip, body) = &self.review.drawn;
        let end = clip.bounds().bottom();
        let shown = (0..)
            .map_while(|line| body.bounds_for_item(line))
            .take_while(|line| line.bottom() <= end)
            .count();
        if body.bounds_for_item(0).is_some() {
            self.review.shown(shown.max(1));
        }
    }

    fn review_chunk_area(&mut self, window: &Window, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let line = f32::from(text::LABEL.line_height);
        let height = u32::from(window.viewport_size().height);
        let rows = height.checked_div(u32::from(text::LABEL.line_height));
        self.review.resize(rows.unwrap_or(height));
        let parts = self.review.chunk()?;
        let wheel = cx.listener(move |shell, event: &gpui::ScrollEvent, _, cx| {
            let pixels = f32::from(event.delta.pixel_delta(px(line)).y);
            shell.measure_review();
            shell.review.wheel(pixels, line);
            cx.notify();
        });
        let part = |rows: &[ViewLine]| lines_view::listed_wrapping(rows, &self.theme);
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(part(&parts.head))
                .child(
                    div()
                        .id("review-chunk")
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .track_scroll(&self.review.drawn.0)
                        .on_scroll(wheel)
                        .child(
                            part(&parts.body)
                                .id("review-body")
                                .track_scroll(&self.review.drawn.1),
                        ),
                )
                .child(part(&parts.foot))
                .into_any_element(),
        )
    }

    fn reveal_review(&mut self) {
        let held = self.tabs.held().view();
        if let Some(at) = held.iter().position(|row| row.selected) {
            self.held_scroll.scroll_to_item(at);
        }
        let rows = self.tabs.lines(Tab::Prs);
        let Some(first) = rows.iter().position(|row| row.selected) else {
            return;
        };
        let line = if first < self.pane_scrolls.reviews.top_item() {
            first
        } else {
            rows.iter().rposition(|row| row.selected).unwrap_or(first)
        };
        self.pane_scrolls.reviews.scroll_to_item(line);
    }

    fn reread_checks(&mut self, cx: &Context<'_, Self>) {
        if self.tabs.take_checks_read() {
            self.read_tab(Tab::Checks, cx);
        }
    }

    fn follow_list(&mut self, tab: Tab, outcome: KeyOutcome, cx: &Context<'_, Self>) {
        if tab == Tab::Prs && outcome != KeyOutcome::Ignored {
            self.reveal_review();
        }
        if tab == Tab::Checks {
            self.follow_checks(outcome, cx);
        }
        if tab == Tab::Finished && outcome != KeyOutcome::Ignored {
            self.read_picked_summary(cx);
            if let Some(row) = self.tabs.finished_shown().position() {
                self.pane_scrolls.finished.scroll_to_item(row);
            }
        }
    }

    fn follow_checks(&mut self, outcome: KeyOutcome, cx: &Context<'_, Self>) {
        self.reread_checks(cx);
        if outcome != KeyOutcome::Ignored {
            checks_view::reveal(&self.pane_scrolls.checks, self.tabs.checks_shown().cursor());
        }
    }

    fn pick_checks(&mut self, pick: &ChecksPick, window: &mut Window, cx: &mut Context<'_, Self>) {
        pick.apply(self.tabs.checks());
        // The clicked control holds the focus, where the shell hears no key.
        if pick.clicked() {
            window.focus(&self.focus, cx);
            checks_view::reveal(&self.pane_scrolls.checks, self.tabs.checks_shown().cursor());
        }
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
        if tab != Tab::Work || !self.tabs.prompting() {
            return false;
        }
        self.tabs
            .work()
            .prompt_key(&key_of(keystroke), keystroke.key_char.as_deref());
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
        self.requests.set_whole(
            self.cover == Cover::None && requests_view::card_in_view(&self.panel.handle),
        );
        let (outcome, job) = self.requests.key(key, typed);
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
        if self.binding_prompt_key(tab, keystroke, cx) {
            return true;
        }
        if tab == Tab::Prs && self.review_diff_key(key, cx) {
            self.ask_thread_write(window, cx);
            return true;
        }
        let window_before = self.tabs.perf_shown().window();
        let view_before = self.tabs.perf_shown().view_shown();
        let sort_before = self.perf_sort();
        let outcome = if tab == Tab::Running {
            self.running_key(key, window, cx)
        } else if tab == Tab::Requests {
            self.requests_key(key, keystroke.key_char.as_deref(), cx)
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
            self.after_work(outcome == KeyOutcome::Consumed, window, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_tab(tab, window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    fn after_work(&mut self, consumed: bool, window: &mut Window, cx: &mut Context<'_, Self>) {
        if consumed {
            self.work_scroll
                .scroll_to_item(self.tabs.work().scroll_row());
            if self.tabs.work().take_refresh() {
                self.refresh_worklist(true, cx);
            }
        }
        if self.tabs.work().take_filter_focus() {
            let field = self.work_filter.focus_handle(cx);
            window.focus(&field, cx);
        }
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
        if self.perf_widgets.filter.read(cx).value() != typed {
            self.perf_widgets
                .filter
                .update(cx, |field, cx| field.set_value(typed, window, cx));
        }
        if self.tabs.perf().take_filter_focus() {
            let field = self.perf_widgets.filter.focus_handle(cx);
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
            self.perf_widgets.scrolls.rewind();
        }
        if let Some(table) = self.tabs.perf_shown().table() {
            if let Some(at) = table.selected {
                self.perf_widgets
                    .scrolls
                    .list
                    .scroll_to_item(at, ScrollStrategy::Nearest);
            }
            if let Some(sort) = table.sort.filter(|_| moved || table.sort != sort_before) {
                table_view::reveal_column(
                    &self.perf_widgets.scrolls.columns,
                    &table.columns,
                    sort.column,
                );
            }
        }
        if self.tabs.perf_shown().dashboard().is_some() {
            self.perf_widgets
                .scrolls
                .rows
                .scroll_to_item(match self.tabs.perf_shown().section() {
                    0 => 0,
                    at => at.saturating_add(1),
                });
        }
        if self.tabs.perf_shown().window() != window_before {
            self.read_tab(Tab::Perf, cx);
        }
        if self.tabs.perf().take_reload() {
            self.reload_perf(cx);
        }
    }

    fn reload_perf(&mut self, cx: &Context<'_, Self>) {
        let Some(daemon) = self.daemon.clone().filter(|daemon| !daemon.is_down()) else {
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

    /// None when it took the read, else gives the event back.
    fn on_overlay_read(&mut self, event: Event, cx: &mut Context<'_, Self>) -> Option<Event> {
        let changed = match event {
            Event::Read(ViewKey::Armadas, body) => {
                self.tab_read(&ViewKey::Armadas, body, cx);
                false
            }
            Event::Read(ViewKey::Review, body) => self.review.apply(body),
            Event::Read(ViewKey::Proposals, body) => self.proposals.apply(body),
            Event::Read(ViewKey::Requests, body) => self.requests.apply(body),
            Event::Read(ViewKey::Thread, body) => self.thread_read(body),
            Event::Read(ViewKey::Components, body) => {
                let found = body
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                    .map(Rc::new);
                std::mem::replace(&mut self.components, found) != self.components
            }
            Event::ChecksStale { queue } => {
                if self.overlay == Overlay::Tab(Tab::Checks)
                    && self.tabs.checks_shows_queue() == queue
                {
                    self.read_tab(Tab::Checks, cx);
                }
                let perf = self.tabs.perf_shown();
                if !queue && self.overlay == Overlay::Tab(Tab::Perf) {
                    self.read_view(perf.runs_key(), cx);
                }
                false
            }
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
            Event::Read(key @ (ViewKey::Prs(_) | ViewKey::Checks), body) => {
                self.tab_read(&key, body, cx);
                false
            }
            Event::Read(ViewKey::Worklist, body) => {
                self.tab_read(&ViewKey::Worklist, body.clone(), cx);
                return Some(Event::Read(ViewKey::Worklist, body));
            }
            Event::Stale(ViewKey::Held(ws)) => self.tabs.held().changed(&ws),
            Event::Stale(ViewKey::Stats) => {
                if self.open_tab() == Some(Tab::Perf) {
                    self.read_view(ViewKey::Stats, cx);
                    self.read_view(ViewKey::Perf(self.tabs.perf_shown().window()), cx);
                }
                false
            }
            Event::Stale(ViewKey::Finished) => {
                if self.open_tab() == Some(Tab::Finished) {
                    self.read_tab(Tab::Finished, cx);
                }
                false
            }
            Event::Stale(key @ ViewKey::FinishedSummary(_)) => {
                if self.open_tab() == Some(Tab::Finished)
                    && self.tabs.finished_shown().view_keys().contains(&key)
                {
                    self.read_view(key, cx);
                }
                false
            }
            Event::Stale(key) => {
                if self.open_tab() == Some(Tab::Running) {
                    self.read_view(key, cx);
                }
                false
            }
            Event::ServerOlder(older) => lines_view::set_server_older(older),
            other @ (Event::Read(..) | Event::Note(_) | Event::Stream(_)) => return Some(other),
        };
        if changed {
            cx.notify();
        }

        None
    }

    fn on_column_read(&mut self, event: Event, cx: &mut Context<'_, Self>) -> Option<Event> {
        if let Event::Read(ViewKey::Turns(ws), body) = event {
            let top = self.top.as_mut().or(self.parked.as_mut());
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

        if let Event::Read(ViewKey::DiffPanel(ws), body) = event {
            if let Ok(text) = body
                && panel_host::read_panel(self, &ws, &text, cx)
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
        if self.diff_column.stale_after_turn(&ws) {
            self.reload_diff(ws, cx);
        }
    }

    fn reload_after_agent(&mut self, ws: String, view: String, cx: &Context<'_, Self>) {
        if self.diff_column.stale_after_agent(&ws, view) {
            self.reload_diff(ws, cx);
        }
    }

    /// Redraws only on a change.
    fn on_event(&mut self, event: Event, cx: &mut Context<'_, Self>) {
        let Some(event) = self.on_overlay_read(event, cx) else {
            return;
        };
        if let Event::Stream(signal) = event {
            self.on_stream(signal, cx);
            return;
        }
        let Some(event) = self.on_column_read(event, cx) else {
            return;
        };
        if let Event::Read(ViewKey::Sidebar, body) = &event {
            let failure = match body {
                Ok(text) => self.take_sidebar(text, cx).err(),
                Err(error) => Some(format!("Server: {error}")),
            };
            if failure.is_none() {
                self.sync_top(cx);
                self.revive_agent(cx);
                self.reread_peek(cx);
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
            self.read_menu(ws, cx);
        }
        let top = self.top.as_mut().or(self.parked.as_mut());
        if top.is_some_and(|top| top.host.apply(event)) {
            cx.notify();
        }
    }

    /// Reads the work list while the list is empty and nothing is suggested; later changes arrive on their own.
    fn suggest_when_empty(&self, cx: &Context<'_, Self>) {
        if self.list_state == ListState::Ready
            && self.controller.workspaces().cards().is_empty()
            && self.controller.suggested().is_empty()
        {
            self.read_view(ViewKey::Worklist, cx);
        }
    }

    /// A frame alone redraws nothing, since only a tooltip shows its time.
    fn on_stream(&mut self, signal: Signal, cx: &mut Context<'_, Self>) {
        if signal == Signal::Frame {
            self.heard.set(Some(Instant::now()));
        }
        if signal == Signal::Opened {
            self.components = None;
        }
        if signal == Signal::Closed {
            lines_view::set_server_older(false);
        }
        if self.link.apply(signal, SystemTime::now()) {
            self.sync_down();
            cx.notify();
        }
    }

    fn sync_down(&mut self) {
        let down = self.link.down();
        if let Some(daemon) = &self.daemon {
            daemon.set_down(down);
        }
        if let Some(top) = self.top.as_mut().or(self.parked.as_mut()) {
            top.host.set_down(down);
        }
    }

    fn disconnected_banner(&self, cx: &Context<'_, Self>) -> Option<impl IntoElement + use<>> {
        if !self.link.down() || self.list.is_none() {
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
                    let list = this.list.as_ref().map(|(link, _)| link);
                    let top = this.top.as_ref().and_then(|top| top.link.as_ref());
                    for link in list.into_iter().chain(top) {
                        link.retry.send(()).unwrap_or_default();
                    }
                })),
            },
            &self.theme,
        ))
    }

    fn open_server_log(&mut self) {
        let dir = self.root.join(".overbridge").join("logs");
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
                heard: Rc::clone(&self.heard),
                components: self.components.clone(),
                build: daemon::own_build(),
                mains,
                apps: self.running_apps,
                limits,
                errors: self.errors.newest().cloned().collect(),
            },
            &self.theme,
        )
        .on_open({
            let shell = cx.entity().downgrade();
            move |screen, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.show(screen, window, cx));
            }
        })
    }

    /// Taken before the panes, so a focused terminal never passes the key on to its agent.
    fn close_needed_on_escape(&mut self, event: &KeyDownEvent) -> bool {
        let closes = self.needed.open && key_of(&event.keystroke).name == "escape";
        if closes {
            self.needed.open = false;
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
        self.needed.open = false;
        match &item.target {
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
        if !self.needed.over_button {
            self.needed.open = false;
            cx.notify();
        }
    }

    fn open_next_needed(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let items = self.needed_items();
        let Some(item) = needed::after(&items, self.needed.last.as_ref()) else {
            self.notice = Some("Nothing needs you".to_owned());
            cx.notify();
            return;
        };
        self.needed.last = Some(item.clone());
        self.open_needed(item, window, cx);
    }

    /// Runs as a frame starts, since every read that changes the list draws one.
    fn watch_needed(&mut self, cx: &Context<'_, Self>) {
        let items = self.needed_items();
        if self.needed.bell.read(&items) {
            self.needed.timer = Some(bell_timer(cx));
        }
    }

    /// False once the flash is over.
    fn bell_tick(&mut self, cx: &mut Context<'_, Self>) -> bool {
        cx.notify();
        self.needed.bell.tick()
    }

    fn needed_button(&self, cx: &Context<'_, Self>) -> Stateful<Div> {
        let count = self.needed_items().len();
        let shell = cx.entity().downgrade();
        let hover = shell.clone();

        div()
            .id("needed-hover")
            .flex_none()
            .on_hover(move |&over, _, cx| {
                let _gone = hover.update(cx, |shell, _| shell.needed.over_button = over);
            })
            .child(
                Button::new("title-needed", count.to_string(), &self.theme)
                    .icon(Lucide::Bell)
                    .variant(Variant::Bell(self.needed.bell.look()))
                    .on_click(move |_, _, cx| {
                        let _gone = shell.update(cx, |shell, cx| {
                            shell.needed.open = !shell.needed.open;
                            cx.notify();
                        });
                    }),
            )
    }

    /// Under the title bar's right end, over the panes.
    fn needed_layer(&self, cx: &Context<'_, Self>) -> Option<Deferred> {
        self.needed.open.then(|| {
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
                        &self.theme,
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
            Goto::Workspace(ws) => self.notice = Some(format!("Workspace {ws} is not listed")),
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
        if self.overlay.covers() {
            self.overlay = Overlay::None;
        }
        self.over.full = None;
        self.diff_column.close_full(ws);
        self.diff_error = None;
        self.focus_top(false);
        self.focus_turns(false);
        self.sync_top(cx);
        if self.controller.prompt().is_none() {
            self.focus_tab(window, cx);
        }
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

    /// Picks only with nothing shown, so a list read never moves the selection, and never behind the Reviews screen.
    fn keep_picked(&mut self, closed: Option<&str>) {
        if self.controller.workspaces().focused().is_none() && self.open_tab() != Some(Tab::Prs) {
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
        self.terminals.retain(listed);
        self.diffs.retain(listed);
        self.diff_column.retain(listed);
        self.composers
            .retain(|workspace, _| workspace == ORCHESTRATOR || listed(workspace));
        self.shells.retain(|workspace| listed(workspace));
        self.editors.retain(|workspace, _| listed(workspace));
        self.follows.retain(|workspace, _| listed(workspace));
        self.over.switches.retain(|workspace, _| listed(workspace));
        self.over.back.retain(|workspace, _| listed(workspace));
    }

    fn set_list_state(&mut self, state: ListState, cx: &mut Context<'_, Self>) {
        if self.list_state == state {
            return;
        }
        self.list_state = state;
        cx.notify();
    }

    /// The pane's keys go to it while it has the keyboard.
    fn route_to_top(&mut self, key: &Key) -> bool {
        self.top_focused
            && self
                .top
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
        if self.cover == Cover::Shortcuts {
            self.cover = Cover::None;
        }
        let leader = self.controller.leader_name();
        let workspaces = self.controller.workspaces();
        let listed: Vec<_> = workspaces
            .cards()
            .iter()
            .map(|card| (card.ws.as_str(), card.iceboxed))
            .collect();
        let (commands, buttons) = self.controller.commands();
        let model = palette_model::model(&palette_model::State {
            here: self.place(),
            leader: leader.as_deref(),
            workspaces: &listed,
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
            covered: self.overlay.covers(),
            server: self.link.state(),
            setup: palette_model::Setup {
                chat: self.chat.enabled,
                editor: std::env::var_os("OB_GUI_EDIT").is_some_and(|file| !file.is_empty()),
            },
            commands,
            buttons,
            header: &self.header_entries(),
            more: &workspaces.focused().map_or_default(|ws| self.more_rows(ws)),
        });
        let palette = cx.new(|cx| {
            CommandPalette::new(model.groups, self.recents.clone(), &self.theme, window, cx)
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
        self.palette = Some(PaletteState {
            choices: model.choices,
            _picked: picked,
        });
        CommandPalette::open(&palette, window, cx);
    }

    fn run_entry(&mut self, id: &SharedString, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(choice) = self
            .palette
            .take()
            .and_then(|mut palette| palette.choices.remove(id.as_ref()))
        else {
            return;
        };
        self.recents.retain(|recent| recent != id);
        self.recents.insert(0, id.clone());
        self.recents.truncate(RECENTS);
        self.notice = None;
        if matches!(choice, Choice::Command(Target::Tab(_))) || id.starts_with("ws:") {
            self.cover = Cover::None;
            self.over.full = None;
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
            Choice::Header(action) => self.header_action(action, cx),
            Choice::More(what) => {
                if let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) {
                    self.more_action(&ws, &what, window, cx);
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
        window.focus(&self.focus, cx);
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
        self.cover = Cover::None;
        self.overlay = Overlay::None;
        // The key acts on the list Fleet shows, before a frame has said so.
        self.sync_screen();
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.focus, cx);
        self.press_list(
            &key_of(&keystroke),
            keystroke.key_char.as_deref(),
            window,
            cx,
        );
        if !from_list && self.controller.prompt().is_none() && !self.controller.awaiting_confirm() {
            self.focus_pane(window, cx);
        }
    }

    fn report(&mut self, message: impl AsRef<str>) {
        self.errors.push(status_bar::epoch_ms(), message.as_ref());
    }

    fn list_note(&self) -> Option<Div> {
        self.notice.as_ref().map(|message| {
            div()
                .px(px(PAD))
                .text_color(rgb(self.theme.color(Token::InkMuted).hex()))
                .child(message.clone())
        })
    }

    fn gallery_layer(&self) -> Option<Stateful<Div>> {
        (self.cover == Cover::Gallery).then(|| {
            let rows = gallery::rows(
                &self.theme,
                self.stub.is_some(),
                self.stats.renders(),
                self.stats.p95_micros(),
            );
            div()
                .id("gallery")
                .absolute()
                .size_full()
                .occlude()
                .overflow_y_scroll()
                .track_scroll(&self.gallery_scroll)
                .bg(rgb(self.theme.color(Token::Deck).hex()))
                .child(component_gallery::section(&self.theme))
                .child(lines_view::listed(&rows, &self.theme))
        })
    }

    /// Shell colours and open diff panes change at once; terminal panes only when started from now on.
    fn apply_theme(&mut self, theme: Theme, cx: &mut Context<'_, Self>) {
        self.diffs.set_theme(theme.clone());
        self.review_diff.set_theme(theme.clone());
        kit::apply(&theme, cx);
        self.terminals.set_theme(theme.clone());
        self.theme = theme;
        cx.notify();
    }

    fn press_button(&mut self, button: &str, cx: &mut Context<'_, Self>) {
        if let Some(theme) = gallery::theme_of(button) {
            self.apply_theme(theme, cx);
            return;
        }
        if button == SHORTCUTS {
            self.show_shortcuts();
            self.shortcuts_by_key = false;
            return;
        }
        if button == gallery::TOGGLE {
            self.cover = if self.cover == Cover::Gallery {
                Cover::None
            } else {
                Cover::Gallery
            };
            return;
        }
        if let Some(scenario) = stub::scenario_of(button) {
            self.notice = self.stub.as_ref().map(|server| {
                server.switch(scenario);
                format!("Scenario: {}", scenario.name())
            });
            return;
        }
        if let Some(top) = self.top.as_mut() {
            top.host.press(button);
        } else {
            writeln!(std::io::stderr(), "ob-gui: press {button}").unwrap_or_default();
        }
    }

    fn perf_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        perf_view::screen(
            self.tabs.perf_shown(),
            &self.theme,
            &self.perf_widgets,
            move |pick, window, cx| {
                shell
                    .update(cx, |shell, cx| shell.pick_perf(&pick, window, cx))
                    .unwrap_or_default();
            },
        )
    }

    /// Drawn whether or not a workspace is focused.
    fn work_rows(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let sorter = shell.clone();
        let selector = shell.clone();
        let folder = shell;
        work_table(
            &self.tabs.work().table(),
            &self.theme,
            &self.work_scroll,
            Clicks {
                sort: move |column, _: &mut Window, cx: &mut App| {
                    sorter
                        .update(cx, |shell, cx| {
                            shell.tabs.work().sort_by(column);
                            shell
                                .work_scroll
                                .scroll_to_item(shell.tabs.work().scroll_row());
                            cx.notify();
                        })
                        .unwrap_or_default();
                },
                fold: move |epic: &str, _: &mut Window, cx: &mut App| {
                    folder
                        .update(cx, |shell, cx| {
                            shell.tabs.work().fold(epic);
                            shell
                                .work_scroll
                                .scroll_to_item(shell.tabs.work().scroll_row());
                            cx.notify();
                        })
                        .unwrap_or_default();
                },
                select: move |index, _: &mut Window, cx: &mut App| {
                    selector
                        .update(cx, |shell, cx| {
                            shell.tabs.work().select(index);
                            cx.notify();
                        })
                        .unwrap_or_default();
                },
            },
        )
    }

    fn review_diff_key(&mut self, key: &Key, cx: &Context<'_, Self>) -> bool {
        let (used, copied) = self.review_diff.route(key, self.tabs.held());
        if let Some(text) = copied {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        if used && self.review_diff.beneath(self.tabs.held()) {
            self.reveal_review();
        }
        used
    }

    fn reviews_area(
        &mut self,
        rows: &[ViewLine],
        window: &Window,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        if let Some(job) = self.review_diff.want(self.tabs.review_targets()) {
            self.load_review_diff(job, cx);
        }
        if let Some(view) = self.tabs.want_held() {
            self.read_view(view, cx);
        }
        self.review_diff.mark(self.tabs.held().model());
        let width = f32::from(window.viewport_size().width);
        let sidebar = layout(
            width,
            f32::from(window.viewport_size().height),
            self.section.list_width,
            self.section.top_height,
            self.controller.column_shown(),
        )
        .sidebar;
        let beside = review_list(width, sidebar);
        let full = self.review_diff.full();
        let diff_shown = beside.is_some() || full;
        let place = diff_shown.then(|| self.review_diff.place()).flatten();
        self.tabs.held().look_at(place);
        let shown = self.tabs.held().model().cloned();
        let spot = shown
            .filter(|_| beside.is_some() && !full)
            .and_then(|review| self.review_diff.spot(&review));
        self.tabs.held().comment_at(spot);
        if self.controller.review_count() == 0 && self.tabs.prs().no_reviews() {
            return empty_state::no_reviews(&self.theme).into_any_element();
        }
        let ask = self.ask_box(cx);
        let held = self.tabs.held().view();
        let findings = (!held.is_empty()).then(|| {
            lines_view::listed_wrapping(&held, &self.theme)
                .id("review-held")
                .max_h(relative(BENEATH))
                .overflow_y_scroll()
                .track_scroll(&self.held_scroll)
        });
        if full {
            let beneath = self.review_diff.beneath(self.tabs.held());
            let asking = self.tabs.asking();
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(self.review_diff_area(window, "Close", cx))
                .children(
                    findings
                        .filter(|_| beneath)
                        .map(|findings| findings.min_h(relative(BENEATH))),
                )
                .children(ask.filter(|_| asking).map(|ask| {
                    // the height the diff is sized around; a longer draft keeps its end in view
                    div()
                        .h(px(f32::from(ASK_BENEATH)))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .justify_end()
                        .overflow_hidden()
                        .child(ask)
                }))
                .into_any_element();
        }
        let lines = || lines_view::scrolled(rows, &self.theme, &self.pane_scrolls.reviews);
        let Some(list) = beside.filter(|_| !self.tabs.review_targets().is_empty()) else {
            return div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(lines()))
                .children(findings)
                .children(ask)
                .into_any_element();
        };
        let lines = div()
            .id("review-list")
            .w(px(list))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(div().flex_1().min_h_0().child(lines()))
            .children(ask)
            .into_any_element();
        let diff = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .children(findings)
            .child(self.review_diff_area(window, "Full diff", cx));
        div()
            .size_full()
            .flex()
            .flex_row()
            .child(lines)
            .child(diff)
            .into_any_element()
    }

    /// The box under the review list that asks the agent about the change in view.
    fn ask_box(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let asking = self.tabs.asking();
        let line = self.tabs.held().ask_line()?;
        let place = self.tabs.held().ask_place();
        let lines: Vec<ViewLine> = place
            .map(|place| ViewLine::plain(place, Token::InkMuted))
            .into_iter()
            .chain([line])
            .collect();

        Some(
            lines_view::listed_wrapping(&lines, &self.theme)
                .id("review-ask")
                .flex_none()
                .border_1()
                .border_color(paint(
                    &self.theme,
                    Some(if asking { Token::Focus } else { Token::Line }),
                ))
                .clickable(&self.theme)
                .on_click(cx.listener(|shell, _: &ClickEvent, _, cx| {
                    shell.tabs.held().ask();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    fn checks_area(&self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();

        checks_view::screen(
            &self.tabs.checks_shown().screen(),
            &self.theme,
            &self.pane_scrolls.checks,
            move |pick, window, cx| {
                shell
                    .update(cx, |shell, cx| shell.pick_checks(&pick, window, cx))
                    .unwrap_or_default();
            },
        )
    }

    fn review_diff_area(
        &mut self,
        window: &Window,
        hint: &'static str,
        cx: &Context<'_, Self>,
    ) -> AnyElement {
        let picker = cx.weak_entity();
        let on_pick: OnPick = Rc::new(move |pick, window, cx| {
            picker
                .update(cx, |shell, cx| shell.pick_in_review_diff(pick, window, cx))
                .unwrap_or_default();
        });
        let status = self.review_diff.status();
        let scope = self.review_diff.scope();
        let beside = !self.review_diff.full();
        let beneath = self.review_diff.beneath(self.tabs.held());
        let asking = self.tabs.asking();
        let viewport = window.viewport_size();
        let width = f32::from(viewport.width);
        let Some(pane) = self.review_diff.pane() else {
            return div()
                .p(px(f32::from(space::S8)))
                .child(status)
                .into_any_element();
        };
        let height = u32::from(viewport.height)
            .saturating_sub(u32::from(size::TITLE_BAR))
            .saturating_sub(u32::from(size::PANE_HEADER));
        let ask = if !beside && asking {
            u32::from(ASK_BENEATH)
        } else {
            0
        };
        let under = if beneath {
            u32::from(viewport.height).saturating_mul(2) / 5
        } else {
            0
        };
        pane.resized(Size {
            width: u32::from(viewport.width),
            height: height.saturating_sub(under.saturating_add(ask)),
        });
        pane.fit_mode(beside);
        let count = read_label(
            pane.state().files().len(),
            pane.hidden().0,
            pane.state().everything(),
        );
        let files = pane.file_column(&on_pick);
        let body = pane.view_picking(&on_pick);
        let scope = scope.map(|scope| {
            Button::new("review-diff-scope", scope, &self.theme)
                .in_bar()
                .variant(Variant::Ghost)
                .on_click(cx.listener(|shell, _, _, cx| {
                    shell.review_diff.toggle_span();
                    cx.notify();
                }))
        });
        let full = Button::new("review-diff-full", hint, &self.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_click(cx.listener(|shell, _, window, cx| {
                shell.review_diff.toggle_full();
                window.focus(&shell.focus, cx);
                cx.notify();
            }));
        full_diff::frame(
            &self.theme,
            div()
                .px(px(f32::from(space::S8)))
                .flex()
                .gap(px(f32::from(space::S8)))
                .children(scope)
                .child(full),
            full_diff::Column {
                width: diff_files(width),
                count,
                files,
            },
            body,
        )
    }

    fn pick_in_review_diff(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(text) = self.review_diff.pick(pick) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.ask_thread_write(window, cx);
        cx.notify();
    }

    fn load_review_diff(&self, job: DiffJob, cx: &Context<'_, Self>) {
        let daemon = self.daemon.clone();
        cx.spawn(async move |this, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move { job.load(daemon.as_ref()) })
                .await;
            this.update(cx, |shell, cx| shell.show_review_diff(loaded, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn show_review_diff(&mut self, loaded: ReadDiffs, cx: &mut Context<'_, Self>) {
        if self.review_diff.install(loaded, self.theme.clone()) {
            cx.notify();
        }
    }

    fn overlay_area(
        &mut self,
        window: &Window,
        detail_width: Option<f32>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if self.overlay != Overlay::Tab(Tab::Work) {
            self.tabs.work().cancel_pick();
        }
        if self.overlay == Overlay::Tab(Tab::Orchestrator) {
            return Some(self.orchestrator_area(window, cx));
        }
        if self.overlay == Overlay::Review
            && let Some(area) = self.review_chunk_area(window, cx)
        {
            return Some(area);
        }
        let rows = match self.overlay {
            Overlay::Review => self.review.lines(),
            Overlay::Tab(Tab::Running) => return Some(self.running_area(window, cx)),
            Overlay::Tab(Tab::Perf) => return Some(self.perf_area(cx)),
            Overlay::Tab(Tab::Finished) => return Some(self.finished_area(cx)),
            Overlay::Tab(Tab::Armada) => return Some(self.armada_area(cx)),
            Overlay::Tab(Tab::Repos) => {
                let mains = &self.controller.workspaces().server().mains;
                return Some(
                    repos_view::screen(mains, &self.repos, &self.theme).into_any_element(),
                );
            }
            Overlay::Tab(tab) => self.tabs.lines(tab),
            Overlay::None | Overlay::Composer | Overlay::Requests | Overlay::Proposals => {
                return None;
            }
        };
        if self.overlay == Overlay::Tab(Tab::Prs) {
            return Some(self.reviews_area(&rows, window, cx));
        }
        if self.overlay == Overlay::Tab(Tab::Checks) {
            return Some(self.checks_area(cx));
        }
        if self.overlay != Overlay::Tab(Tab::Work) {
            return Some(lines_view::lines(&rows, &self.theme).into_any_element());
        }
        let now = i64::try_from(status_bar::epoch_ms()).unwrap_or_default();
        self.tabs.work().set_now(now);
        self.tabs
            .work()
            .set_needs_you(self.controller.needs_you().clone());
        let table = if self.tabs.work().graph_on() {
            self.work_graph_area(cx)
        } else {
            self.work_rows(cx)
        };
        let picks = self.work_picks_area(cx);
        let shell = cx.entity().downgrade();
        let side = self.work_panel(detail_width, cx);
        // a window too narrow for both shows the panel in the list's place
        let (table, panel) = match (detail_width, side) {
            (None, Some(side)) => (side, None),
            (_, side) => (table, side),
        };
        let switches = self.work_switches(cx);
        let bar = work_bar(
            self.tabs.work().chips(),
            &self.work_filter,
            &self.theme,
            switches,
            move |chip, _, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.tabs.work().toggle(chip);
                        cx.notify();
                    })
                    .unwrap_or_default();
            },
        );
        Some(
            div()
                .flex()
                .flex_col()
                .size_full()
                .child(bar)
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .min_h_0()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .children(picks)
                                .child(div().flex_1().min_h_0().child(table)),
                        )
                        .children(panel),
                )
                .into_any_element(),
        )
    }

    fn graph_sender(cx: &Context<'_, Self>) -> OnInput {
        let shell = cx.entity().downgrade();

        Rc::new(move |input, window, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.on_graph(input, window, cx));
        })
    }

    fn work_switches(&mut self, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        let viewer = cx.entity().downgrade();
        let grouper = viewer.clone();
        let graph = self.tabs.work().graph_on();
        let scoper = viewer.clone();
        let scope = scope_switch(
            self.tabs.work().scope(),
            &self.theme,
            move |scope, _, cx| {
                let _gone = scoper.update(cx, |shell, cx| shell.show_scope(scope, cx));
            },
        );
        let mut switches = vec![scope.into_any_element()];
        switches.extend(self.project_picker(cx));
        switches.push(
            view_switch(graph, &self.theme, move |graph, _, cx| {
                let _gone = viewer.update(cx, |shell, cx| {
                    shell.tabs.work().set_graph(graph);
                    cx.notify();
                });
            })
            .into_any_element(),
        );
        if graph {
            let epic_level = self.tabs.work().epic_level();
            let level = self.work_level(epic_level, cx);
            switches.push(level.into_any_element());
            if epic_level {
                switches.extend(self.initiative_picker(cx));
            }
            let view = *self.tabs.work().graph_view();
            let input = Self::graph_sender(cx);
            switches.push(controls(&self.theme, &view, &input).into_any_element());
        } else {
            let chosen = self.tabs.work().grouping();
            let grouping = group_switch(chosen, &self.theme, move |grouping, _, cx| {
                let _gone = grouper.update(cx, |shell, cx| shell.group_work(grouping, cx));
            });
            switches.push(grouping.into_any_element());
            switches.push(self.show_blocked_button(cx));
        }
        switches.push(self.matches_button(cx));

        switches
    }

    fn show_blocked_button(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        let shell = cx.entity().downgrade();
        let show = self.tabs.work().shows_blocked();

        blocked_toggle(show, &self.theme, move |show, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.tabs.work().set_show_blocked(show);
                cx.notify();
            });
        })
        .into_any_element()
    }

    fn matches_button(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        let count = self.tabs.work().guesses_to_check();
        let label = if count == 0 {
            "Levels and matches".to_owned()
        } else {
            format!("Levels and matches, {count} to check")
        };
        let shell = cx.entity().downgrade();

        Button::new("work-matches-toggle", label, &self.theme)
            .variant(Variant::Secondary)
            .on_click(move |_, _, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.tabs.work().toggle_matches();
                    cx.notify();
                });
            })
            .into_any_element()
    }

    fn work_level(&self, epic_level: bool, cx: &Context<'_, Self>) -> SegmentedControl {
        let shell = cx.entity().downgrade();

        level_switch(epic_level, &self.theme, move |epic_level, _, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.show_level(epic_level, cx));
        })
    }

    fn show_level(&mut self, epic_level: bool, cx: &mut Context<'_, Self>) {
        self.tabs.work().set_epic_level(epic_level);
        cx.notify();
    }

    fn show_initiative(&mut self, initiative: Option<String>, cx: &mut Context<'_, Self>) {
        self.tabs.work().set_initiative(initiative);
        cx.notify();
    }

    fn initiative_picker(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let all = self.tabs.work().initiatives();
        if all.is_empty() {
            return None;
        }
        let chosen = self.tabs.work().initiative().map(str::to_owned);
        let label = all
            .iter()
            .find(|(key, _)| Some(key) == chosen.as_ref())
            .map_or_else(
                || format!("All initiatives {}", all.len()),
                |(_, title)| title.clone(),
            );
        let shell = cx.entity().downgrade();
        let button = Button::new("work-initiative", label, &self.theme)
            .variant(Variant::Secondary)
            .icon(Lucide::ChevronDown)
            .on_click(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.click_initiatives(window, cx));
            });
        let pressed = cx.weak_entity();

        Some(
            div()
                .flex()
                .flex_col()
                .capture_any_mouse_down(move |_, _, cx| {
                    let _gone = pressed.update(cx, |shell, _| {
                        shell.tabs.initiative_menu.was_open =
                            shell.tabs.initiative_menu.open.is_some();
                    });
                })
                .child(button)
                .children(
                    self.tabs
                        .initiative_menu
                        .open
                        .as_ref()
                        .map(|menu| menu.hanging(&self.theme)),
                )
                .into_any_element(),
        )
    }

    fn show_scope(&mut self, scope: WorklistScope, cx: &mut Context<'_, Self>) {
        if self.tabs.work().choose_scope(scope) {
            self.refresh_worklist(false, cx);
            cx.notify();
        }
    }

    fn show_project(&mut self, project: Option<String>, cx: &mut Context<'_, Self>) {
        self.tabs.work().choose_project(project);
        cx.notify();
    }

    fn project_picker(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let chosen = self.tabs.work().project().map(str::to_owned);
        if chosen.is_none() && self.tabs.work().projects().len() < 2 {
            return None;
        }
        let label = chosen.unwrap_or_else(|| "All projects".to_owned());
        let shell = cx.entity().downgrade();
        let button = Button::new("work-project", label, &self.theme)
            .variant(Variant::Secondary)
            .icon(Lucide::ChevronDown)
            .on_click(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.click_projects(window, cx));
            });
        let pressed = cx.weak_entity();

        Some(
            div()
                .flex()
                .flex_col()
                .capture_any_mouse_down(move |_, _, cx| {
                    let _gone = pressed.update(cx, |shell, _| {
                        shell.tabs.project_menu.was_open = shell.tabs.project_menu.open.is_some();
                    });
                })
                .child(button)
                .children(
                    self.tabs
                        .project_menu
                        .open
                        .as_ref()
                        .map(|menu| menu.hanging(&self.theme)),
                )
                .into_any_element(),
        )
    }

    fn click_projects(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if std::mem::take(&mut self.tabs.project_menu.was_open) {
            return;
        }
        let shell = cx.entity().downgrade();
        let entry = |label: String, project: Option<String>| {
            let shell = shell.clone();
            Entry::Item(Item::new(label).on_click(move |_, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.show_project(project.clone(), cx));
            }))
        };
        let entries: Vec<Entry> = std::iter::once(entry("All projects".to_owned(), None))
            .chain(
                self.tabs
                    .work()
                    .projects()
                    .into_iter()
                    .map(|project| entry(project.clone(), Some(project))),
            )
            .collect();
        let menu = Dropped::open(&entries, &self.theme, window, cx, |shell, cx| {
            shell.tabs.project_menu.open = None;
            cx.notify();
        });
        self.tabs.project_menu.open = Some(menu);
        cx.notify();
    }

    fn click_initiatives(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if std::mem::take(&mut self.tabs.initiative_menu.was_open) {
            return;
        }
        let shell = cx.entity().downgrade();
        let entry = |label: String, key: Option<String>| {
            let shell = shell.clone();
            Entry::Item(Item::new(label).on_click(move |_, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.show_initiative(key.clone(), cx));
            }))
        };
        let entries: Vec<Entry> = std::iter::once(entry("All initiatives".to_owned(), None))
            .chain(
                self.tabs
                    .work()
                    .initiatives()
                    .into_iter()
                    .map(|(key, title)| entry(title, Some(key))),
            )
            .collect();
        let menu = Dropped::open(&entries, &self.theme, window, cx, |shell, cx| {
            shell.tabs.initiative_menu.open = None;
            cx.notify();
        });
        self.tabs.initiative_menu.open = Some(menu);
        cx.notify();
    }

    fn work_graph_area(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        let Some(graph) = self.tabs.work().graph() else {
            return self.work_rows(cx);
        };
        let input = Self::graph_sender(cx);

        let view = *self.tabs.work().graph_view();
        let table = self.tabs.work().table();

        div()
            .flex()
            .flex_col()
            .size_full()
            .child(lines_view::listed(&table.above, &self.theme))
            .child(div().flex_1().min_h_0().child(work_graph(
                graph,
                view,
                &self.theme,
                &input,
                &ob_gui_views::EdgeKind::ALL,
            )))
            .child(lines_view::listed(&table.below, &self.theme))
            .into_any_element()
    }

    fn on_graph(&mut self, input: GraphInput, window: &mut Window, cx: &mut Context<'_, Self>) {
        let redraw = if self.overlay == Overlay::Tab(Tab::Armada) {
            self.armada_graph_input(input)
        } else {
            self.graph_input(input)
        };
        if let Some(goto) = self.tabs.take_open() {
            self.follow(goto, window, cx);
        }
        if redraw {
            cx.notify();
        }
    }

    fn group_work(&mut self, grouping: Grouping, cx: &mut Context<'_, Self>) {
        self.tabs.work().set_grouping(grouping);
        self.work_scroll
            .scroll_to_item(self.tabs.work().scroll_row());
        cx.notify();
    }

    fn armada_graph_input(&mut self, input: GraphInput) -> bool {
        let pane = self.tabs.armada();
        match input {
            GraphInput::Measured(size) => {
                return pane.graph().is_some_and(|graph| {
                    pane.graph_view_mut()
                        .settle(size, (graph.width, graph.height), None)
                });
            }
            GraphInput::Pick(index) => {
                if pane.graph_view().dragged() {
                    return false;
                }
                pane.open_item(index);
            }
            GraphInput::Press(at) => {
                pane.graph_view_mut().press(at);
                return false;
            }
            GraphInput::Drag(at) => return pane.graph_view_mut().drag(at),
            GraphInput::Release => {
                pane.graph_view_mut().release();
                return false;
            }
            GraphInput::Pan(by) => pane.graph_view_mut().move_by(by.0, by.1),
            GraphInput::Zoom(factor, at) => pane.graph_view_mut().zoom_at(factor, at),
            GraphInput::Fit => pane.graph_view_mut().ask_fit(),
        }

        true
    }

    fn graph_input(&mut self, input: GraphInput) -> bool {
        let work = self.tabs.work();
        match input {
            GraphInput::Measured(size) => {
                let Some(graph) = work.graph() else {
                    return false;
                };
                let selected = graph
                    .nodes
                    .iter()
                    .find(|node| node.selected)
                    .map(|node| ((node.left, node.top), graph.node));

                return work
                    .graph_view_mut()
                    .settle(size, (graph.width, graph.height), selected);
            }
            GraphInput::Press(at) => {
                work.graph_view_mut().press(at);
                return false;
            }
            GraphInput::Drag(at) => return work.graph_view_mut().drag(at),
            GraphInput::Release => {
                work.graph_view_mut().release();
                return false;
            }
            GraphInput::Pan(by) => work.graph_view_mut().move_by(by.0, by.1),
            GraphInput::Zoom(factor, at) => work.graph_view_mut().zoom_at(factor, at),
            GraphInput::Fit => work.graph_view_mut().ask_fit(),
            GraphInput::Pick(index) => {
                if work.graph_view().dragged() {
                    return false;
                }
                work.pick_node(index);
            }
        }

        true
    }

    fn work_picks_area(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let picks = self.tabs.work().picks()?;
        let opener = cx.entity().downgrade();
        let starter = opener.clone();

        Some(work_picks(
            picks,
            &self.theme,
            PickActions {
                open: move |key: &str, _: &mut Window, cx: &mut App| {
                    opener
                        .update(cx, |shell, cx| {
                            shell.tabs.work().select_key(key);
                            shell
                                .work_scroll
                                .scroll_to_item(shell.tabs.work().scroll_row());
                            cx.notify();
                        })
                        .unwrap_or_default();
                },
                start: move |key: &str, repo: &str, _: &mut Window, cx: &mut App| {
                    let _gone = starter.update(cx, |shell, cx| shell.start_pick(key, repo, cx));
                },
            },
        ))
    }

    fn answer_guess(&mut self, guess: &GuessLine, link: bool, cx: &mut Context<'_, Self>) {
        self.tabs.work().answer_guess(guess, link);
        if let Some((from, call)) = self.tabs.take_call() {
            self.post_tab_call(from, call, cx);
        }
        cx.notify();
    }

    fn press_levels(
        &mut self,
        press: LevelsPress,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match press {
            LevelsPress::Change => {
                let mapping = self.tabs.work().levels();
                let fields: Vec<_> = LEVEL_FIELDS
                    .iter()
                    .map(|field| level_field(field, &mapping, window, cx))
                    .collect();
                if let Some(first) = fields.first() {
                    window.focus(&first.focus_handle(cx), cx);
                }
                self.levels_fields = Some(fields);
            }
            LevelsPress::Save => {
                let texts: Vec<String> = self
                    .levels_fields
                    .iter()
                    .flatten()
                    .map(|field| field.read(cx).value().to_string())
                    .collect();
                if !texts.is_empty() {
                    self.tabs.work().save_levels(&texts);
                }
                if let Some((from, call)) = self.tabs.take_call() {
                    self.post_tab_call(from, call, cx);
                }
                window.focus(&self.focus, cx);
            }
            LevelsPress::Cancel => {
                self.levels_fields = None;
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    /// Escape cancels an open edit, also after a failed save left no field focused.
    fn leave_levels(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let editing = self.overlay == Overlay::Tab(Tab::Work)
            && self.levels_fields.is_some()
            && self.tabs.work().matches().is_some();
        if !editing || keystroke.key != "escape" {
            return false;
        }
        self.press_levels(LevelsPress::Cancel, window, cx);

        true
    }

    fn work_panel(&mut self, width: Option<f32>, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if let Some(matches) = self.tabs.work().matches() {
            let answering = cx.entity().downgrade();
            let pressing = cx.entity().downgrade();

            return Some(matches_panel(
                matches,
                width,
                &self.theme,
                &LevelsView {
                    editing: self.levels_fields.as_deref(),
                    press: Rc::new(move |press, window, cx| {
                        let _gone =
                            pressing.update(cx, |shell, cx| shell.press_levels(press, window, cx));
                    }),
                },
                move |guess, link, _, cx| {
                    let _gone =
                        answering.update(cx, |shell, cx| shell.answer_guess(guess, link, cx));
                },
            ));
        }
        self.levels_fields = None;
        let width = width?;
        let detail = self.tabs.work().detail()?;
        let jumper = cx.entity().downgrade();
        let starter = jumper.clone();

        Some(work_detail(
            detail,
            width,
            &self.theme,
            PanelActions {
                open: |link: &str, _: &mut Window, cx: &mut App| {
                    cx.open_url(link);
                },
                start: move |repo: &str, _: &mut Window, cx: &mut App| {
                    let _gone = starter.update(cx, |shell, cx| shell.start_ticket(repo, cx));
                },
                jump: move |key: &str, _: &mut Window, cx: &mut App| {
                    jumper
                        .update(cx, |shell, cx| {
                            shell.tabs.work().select_key(key);
                            shell
                                .work_scroll
                                .scroll_to_item(shell.tabs.work().scroll_row());
                            cx.notify();
                        })
                        .unwrap_or_default();
                },
            },
        ))
    }

    fn orchestrator_area(&mut self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let id = Terminals::orchestrator_id();
        let keyboard = self
            .terminals
            .focus_handle(&id, cx)
            .is_some_and(|handle| handle.contains_focused(window, cx));
        let shown = self.thread_shown();
        let content = if shown {
            self.terminals.hide_all();
            let thread = self.thread.render(&self.theme, &cx.weak_entity());
            let rows = self.root_composer().lines();
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().child(thread))
                .child(
                    lines_view::flowed(&rows, &self.theme)
                        .debug_selector(|| "orchestrator-prompt".to_owned()),
                )
                .into_any_element()
        } else {
            match self.terminals.view(&id) {
                Ok(view) => view,
                Err(message) => {
                    lines_view::fault(&message);
                    self.unavailable("Terminal unavailable")
                }
            }
        };
        let content = if self.chat.enabled && self.thread.has_thread() {
            self.with_switch(shown, content, cx)
        } else {
            content
        };

        let button = self.picker_button(ORCHESTRATOR, cx);
        let panel = self.picker_panel(ORCHESTRATOR, cx);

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

        orchestrator::screen(&self.theme, content, keyboard, &self.thread.facts, picker)
    }

    fn settings_of(&self, ws: &str) -> Option<&AgentSettings> {
        if ws == ORCHESTRATOR {
            self.thread.facts.settings()
        } else {
            self.heading.settings(ws)
        }
    }

    fn with_switch(&self, shown: bool, content: AnyElement, cx: &Context<'_, Self>) -> AnyElement {
        let label = if shown { "Terminal" } else { "Thread" };
        let switch = Button::new("orchestrator-switch", label, &self.theme)
            .variant(Variant::Ghost)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.switch_thread(shown, window, cx);
            }));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(div().flex().justify_end().child(switch))
            .child(div().flex_1().min_h_0().child(content))
            .into_any_element()
    }

    fn vacant_area(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let empty = self.controller.workspaces().cards().is_empty();
        match workspace_list::shown(&self.list_state, empty, self.controller.restore())? {
            Shown::Loading => Some(empty_state::loading(&self.theme).into_any_element()),
            Shown::Restoring(restore) => {
                Some(empty_state::restoring(&self.theme, restore).into_any_element())
            }
            Shown::NoWorkspaces => {
                let open = Button::new("open-work-list", "Open Work", &self.theme).on_click(
                    cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_tab(Tab::Work, window, cx);
                    }),
                );
                let ask = Button::new("ask-orchestrator", "Ask the orchestrator", &self.theme)
                    .disabled(self.link.down())
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_tab(Tab::Orchestrator, window, cx);
                    }));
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
                    empty_state::no_workspaces(&self.theme, items, &pressed, buttons.collect())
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
        .clickable(&self.theme)
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.carry_out(Outcome::Act(call.clone()), window, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// None while there is nothing to suggest.
    fn start_button(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let item = self.controller.suggested().first()?;
        let label = format!("Start an agent on {}", empty_state::item_name(&item.id));
        let call = start_call(&item.repo, &item.id);
        let button = Button::new("start-suggested", label, &self.theme)
            .variant(Variant::Primary)
            .disabled(self.link.down())
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.carry_out(Outcome::Act(call.clone()), window, cx);
                cx.notify();
            }));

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
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn pick_in_diff(
        &mut self,
        workspace: &str,
        pick: Pick,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        if let Some(pane) = self.diffs.get(workspace) {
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
        window.focus(&self.focus, cx);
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
        if let Some(pane) = self.diffs.get(workspace) {
            change(pane);
        }
        window.focus(&self.focus, cx);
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

    /// Widens the context, and narrows it again.
    fn context_button(&self, workspace: &str, label: String, cx: &Context<'_, Self>) -> Button {
        let shell = cx.weak_entity();
        let name = workspace.to_owned();
        Button::new("diff-context", label, &self.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_click(move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.change_diff(&name, window, cx, DiffPane::toggle_relaxed);
                    })
                    .unwrap_or_default();
            })
    }

    fn diff_area(&mut self, workspace: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let (header, body) = self.diff_parts(workspace, true, cx)?;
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

    fn full_diff_area(&mut self, window: &Window, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let workspace = self.full_diff()?.to_owned();
        let (header, body) = self.diff_parts(&workspace, false, cx)?;
        let picker = cx.weak_entity();
        let diff_of = workspace.clone();
        let on_pick: OnPick = Rc::new(move |pick, window, cx| {
            picker
                .update(cx, |shell, cx| {
                    shell.pick_in_diff(&diff_of, pick, window, cx);
                })
                .unwrap_or_default();
        });
        let pane = self.diffs.get(&workspace)?;
        let count = read_label(
            pane.state().files().len(),
            pane.hidden().0,
            pane.state().everything(),
        );
        let column = pane.file_column(&on_pick);
        let shell = cx.weak_entity();
        let close = Button::new("diff-close", "Close", &self.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .on_click(move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.close_full_diff(window, cx);
                        cx.notify();
                    })
                    .unwrap_or_default();
            });
        let header = header
            .child(div().flex_1())
            .child(div().child(workspace))
            .child(close);
        Some(full_diff::frame(
            &self.theme,
            header,
            full_diff::Column {
                width: diff_files(f32::from(window.viewport_size().width)),
                count,
                files: column,
            },
            body,
        ))
    }

    fn diff_parts(
        &mut self,
        workspace: &str,
        narrow: bool,
        cx: &Context<'_, Self>,
    ) -> Option<(Div, AnyElement)> {
        let pane = self.diffs.get(workspace)?;
        pane.fit_mode(narrow);
        let selected = SCOPES
            .iter()
            .position(|listed| *listed == pane.scope())
            .unwrap_or(0);
        let hint = pane.refused().or_else(|| pane.note());
        let hint = hint.map(str::to_owned);
        let everything = pane.state().everything();
        let (hidden_files, hidden_lines) = pane.hidden();
        let total = pane.state().files().len();
        let views = [
            format!("Focused {}", total.saturating_sub(hidden_files)),
            format!("Everything {total}"),
        ];
        let context = pane
            .context_lines()
            .filter(|_| !everything)
            .map(|lines| format!("Context {lines}"));
        let hidden = (!everything && (hidden_files > 0 || hidden_lines > 0))
            .then(|| hidden_label(hidden_files, hidden_lines));
        let hint = hint.or(hidden);
        let mut labels = SCOPES.map(|scope| scope_label(scope).to_owned());
        let pinned = pane.turn().filter(|turn| !turn.latest);
        if let (Some(turn), Some(last)) = (pinned, labels.last_mut()) {
            *last = format!("Turn {}", turn.clock);
        }
        let picker = cx.weak_entity();
        let diff_of = workspace.to_owned();
        let on_pick: OnPick = Rc::new(move |pick, window, cx| {
            picker
                .update(cx, |shell, cx| {
                    shell.pick_in_diff(&diff_of, pick, window, cx);
                })
                .unwrap_or_default();
        });
        let body = pane.view_picking(&on_pick);
        let shell = cx.weak_entity();
        let name = workspace.to_owned();
        let switch = SegmentedControl::new("diff-scope", labels, selected, &self.theme)
            .in_bar()
            .on_select(move |index, window, cx| {
                let Some(scope) = SCOPES.get(index) else {
                    return;
                };
                shell
                    .update(cx, |shell, cx| shell.pick_scope(&name, *scope, window, cx))
                    .unwrap_or_default();
            });
        let shell = cx.weak_entity();
        let name = workspace.to_owned();
        let view_switch =
            SegmentedControl::new("diff-view", views, usize::from(everything), &self.theme)
                .in_bar()
                .on_select(move |index, window, cx| {
                    shell
                        .update(cx, |shell, cx| {
                            shell.show_everything(&name, index == 1, window, cx);
                        })
                        .unwrap_or_default();
                });
        let context = context.map(|label| self.context_button(workspace, label, cx));
        let height = header_height(self.placement(workspace));
        let header = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .overflow_hidden()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .h(px(f32::from(height)))
            .px(px(f32::from(space::S8)))
            .child(switch)
            .child(view_switch)
            .children(context)
            .children(hint.map(|hint| {
                div()
                    .text_color(rgb(self.theme.color(Token::InkMuted).hex()))
                    .child(hint)
            }));
        Some((header, body))
    }

    fn pane_area(
        &mut self,
        window: &Window,
        sizes: Layout,
        keyboard: bool,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        if let Some(rows) = self.overlay_area(window, sizes.detail, cx) {
            return Some(rows);
        }
        let main = self.main_area(cx);
        let area = f32::from(window.viewport_size().width) - sizes.sidebar;
        let fitted = self.right_fit(sizes, f32::from(window.viewport_size().width));
        if fitted == Fit::Hidden {
            return main;
        }
        let over = fitted == Fit::Over;
        let width = if over { area } else { fitted.beside() };
        let Some(panel) = self.side_panel(width, keyboard, cx) else {
            return main;
        };

        if over {
            return Some(div().size_full().flex().child(panel).into_any_element());
        }
        let handle = self.right_handle(width, cx);
        let whole = self.overlay == Overlay::Proposals && self.proposals.whole();
        let least = if whole { sizes.wide } else { 0.0 };
        Some(
            div()
                .id("right-drawer")
                .size_full()
                .flex()
                .relative()
                .on_drag_move(
                    cx.listener(move |shell, moved: &DragMoveEvent<RightDrag>, _, cx| {
                        let right = f32::from(moved.bounds.right());
                        let pointer = f32::from(moved.event.position.x);
                        let area = f32::from(moved.bounds.size.width);
                        let width = (right - pointer).max(least);
                        shell.drawers.right = shell.drawers.right.dragged(width, area);
                        shell.drawers.drag = Drag::Held;
                        cx.notify();
                    }),
                )
                .child(div().flex_1().min_w_0().children(main))
                .child(panel)
                .child(handle)
                .into_any_element(),
        )
    }

    fn press_request(&mut self, name: &str, cx: &mut Context<'_, Self>) {
        let key = Key {
            name: name.to_owned(),
            modifiers: Modifiers::NONE,
        };
        self.requests_key(&key, None, cx);
        cx.notify();
    }

    fn scroll_panel(&mut self, title: &'static str, anchor: usize, cursor: usize) {
        if self.panel.anchor != Some((title, anchor, cursor)) {
            self.panel.anchor = Some((title, anchor, cursor));
            self.panel.handle.scroll_to_top_of_item(anchor);
        }
    }

    /// The proposal's head and question stay put around its scrolled text.
    fn proposal_panel(&mut self, cx: &Context<'_, Self>) -> AnyElement {
        self.panel.show(self.proposals.body());
        let at = (
            "Proposals",
            self.proposals.anchor(),
            self.proposals.cursor(),
        );
        if self.panel.anchor != Some(at) {
            self.panel.anchor = Some(at);
            self.panel.proposal.scroll_to(ListOffset {
                item_ix: at.1,
                offset_in_item: px(0.0),
            });
        }
        let rows = Rc::clone(&self.panel.text);
        let theme = self.theme.clone();
        let buttons = self.proposals.buttons();
        let notable = buttons.iter().any(|button| button.key == "n");
        let shell = cx.entity().downgrade();
        let text = list(self.panel.proposal.clone(), move |index, _, _| {
            let row = rows
                .get(index)
                .map_or_else(div, |row| lines_view::wrapped_row(row, &theme).w_full());
            if !notable {
                return row.into_any_element();
            }
            let shell = shell.clone();
            div()
                .id(("proposal-line", index))
                .debug_selector(move || format!("proposal-line-{index}"))
                .w_full()
                .child(row)
                .clickable(&theme)
                .on_click(move |_, _, cx| note_line(&shell, index, cx))
                .into_any_element()
        });

        let said = self.proposals.foot();
        if self.panel.said != said {
            self.panel.foot.scroll_to_bottom();
            self.panel.said.clone_from(&said);
        }

        let on_press = proposal_presses(cx.entity().downgrade());
        let bar = (!buttons.is_empty()).then(|| {
            requests_view::button_bar("proposal-button", &buttons, &self.theme, &on_press)
                .p(px(f32::from(size::DRAWER_PAD)))
        });
        let head = self.proposals.head();
        let shown: String = head.iter().take(2).map(ViewLine::text).collect();

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id(SharedString::from(shown))
                    .max_h(relative(0.3))
                    .overflow_y_scroll()
                    .child(lines_view::wrapped_block(&head, &self.theme)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(f32::from(size::DRAWER_PAD)))
                    .child(text.size_full()),
            )
            .child(
                div()
                    .id("proposal-foot")
                    .max_h(relative(0.5))
                    .overflow_y_scroll()
                    .track_scroll(&self.panel.foot)
                    .child(lines_view::wrapped_block(&said, &self.theme)),
            )
            .children(bar)
            .into_any_element()
    }

    fn side_panel(
        &mut self,
        width: f32,
        keyboard: bool,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let (title, content) = match self.overlay {
            Overlay::Requests => {
                let sections = self.requests.sections();
                self.scroll_panel("Requests", 0, self.requests.cursor());
                let on_press = request_presses(cx.entity().downgrade());
                let content =
                    requests_view::panel(&sections, &self.theme, &self.panel.handle, &on_press);
                ("Requests", content)
            }
            Overlay::Proposals => ("Proposals", self.proposal_panel(cx)),
            Overlay::None | Overlay::Review | Overlay::Composer | Overlay::Tab(_) => return None,
        };

        Some(
            div()
                .w(px(width))
                .flex_none()
                .min_h_0()
                .border_l_1()
                .border_color(rgb(self.theme.color(Token::Line).hex()))
                .capture_any_mouse_down(cx.listener(|shell, _, window, cx| {
                    shell.drawers.idle = false;
                    shell.focus_top(false);
                    shell.focus_turns(false);
                    window.focus(&shell.focus, cx);
                    cx.notify();
                }))
                .child(
                    PaneFrame::new(&self.theme, title.to_owned(), content)
                        .keyboard(keyboard && !self.drawers.idle),
                )
                .into_any_element(),
        )
    }

    fn main_area(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return self.vacant_area(cx);
        };
        if self.overlay == Overlay::Composer
            && let Some(host) = self.composers.get_mut(&workspace)
        {
            let rows = host.lines();
            return Some(lines_view::lines(&rows, &self.theme).into_any_element());
        }
        let placement = self.placement(&workspace);
        let Some(sides) = split_view::split_sides(self).filter(|_| placement != Placement::Full)
        else {
            let content = self.tab_content(&workspace, cx);
            return Some(self.framed_pane(&workspace, None, content, cx));
        };
        if self.overlay.is_panel() {
            // The side panel takes the diff's place.
            let side = sides.beside_panel();
            return Some(split_view::side_pane(self, &workspace, side, cx));
        }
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
            let right_hidden = self.overlay == Overlay::None
                && !self.diff_column.split.shows.includes(Side::Right);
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
        let column = div()
            .w(px(self.diff_column.px))
            .flex_none()
            .min_h_0()
            .border_l_1()
            .border_color(rgb(self.theme.color(Token::Line).hex()))
            .child(split_view::side_pane(self, &workspace, Side::Right, cx));
        let handle = self.split_handle(cx);
        Some(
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
                        shell.diff_column.split = Split::dragged(right - pointer, main);
                        shell.diff_column.dragging = true;
                        cx.notify();
                    }),
                )
                .child(div().flex_1().min_w_0().child(pane))
                .child(column)
                .child(handle)
                .into_any_element(),
        )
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
            IconButton::new(id, icon, name, &self.theme).on_click(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.show_sides(shows, window, cx);
                    cx.notify();
                });
            }),
        )
    }

    /// What a side's header offers: maximize and hide, or restore while the other is hidden.
    fn side_buttons(&self, side: Side, cx: &Context<'_, Self>) -> Vec<AnyElement> {
        if self.diff_column.split.shows == Shows::only(side) {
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
        let line = rgb(self.theme.color(Token::Line).hex());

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
        self.divider("split-handle", Divider::Right(self.diff_column.px))
            .on_drag(SplitDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(cx.listener(|shell, click: &ClickEvent, _, cx| {
                if click.click_count() == 2 {
                    shell.diff_column.split = Split::default();
                    shell.save_layout(cx);
                    cx.notify();
                }
            }))
    }

    fn right_handle(&self, width: f32, cx: &Context<'_, Self>) -> impl IntoElement + use<> {
        self.divider("right-handle", Divider::Right(width))
            .on_drag(RightDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(cx.listener(|shell, click: &ClickEvent, _, cx| {
                if click.click_count() == 2 {
                    shell.drawers.right = shell.drawers.right.reset();
                    shell.save_layout(cx);
                    cx.notify();
                }
            }))
    }

    fn left_handle(&self, width: f32, cx: &Context<'_, Self>) -> impl IntoElement + use<> {
        self.divider("left-handle", Divider::Left(width))
            .on_drag(LeftDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(cx.listener(|shell, click: &ClickEvent, _, cx| {
                if click.click_count() == 2 {
                    shell.drawers.left = shell.drawers.left.reset();
                    shell.save_layout(cx);
                    cx.notify();
                }
            }))
    }

    fn bottom_handle(&self, height: f32, cx: &Context<'_, Self>) -> impl IntoElement + use<> {
        self.divider("bottom-handle", Divider::Bottom(height))
            .on_drag(BottomDrag, |_, _, _, cx| cx.new(|_| Empty))
            .on_click(cx.listener(|shell, click: &ClickEvent, _, cx| {
                if click.click_count() == 2 {
                    shell.drawers.bottom = shell.drawers.bottom.reset();
                    shell.save_layout(cx);
                    cx.notify();
                }
            }))
    }

    /// Lies over the drawer's inner border, so it takes no room. A line shows while it is dragged.
    fn divider(&self, id: &'static str, side: Divider) -> Stateful<Div> {
        let half = f32::from(size::SPLIT_HANDLE) / 2.0;
        let thick = px(f32::from(size::SPLIT_HANDLE));
        let dragging = if id == "split-handle" {
            self.diff_column.dragging
        } else {
            self.drawers.drag == Drag::Held
        };
        let line = div()
            .absolute()
            .bg(rgb(self.theme.color(Token::Focus).hex()));
        let handle = div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .absolute()
            .occlude();
        let (handle, line) = match side {
            Divider::Right(width) => (
                handle.top_0().bottom_0().right(px(width - half)).w(thick),
                line.left(px(half - 1.0)).h_full().w(px(2.0)),
            ),
            Divider::Left(width) => (
                handle.top_0().bottom_0().left(px(width - half)).w(thick),
                line.left(px(half - 1.0)).h_full().w(px(2.0)),
            ),
            Divider::Bottom(height) => (
                handle.left_0().right_0().bottom(px(height - half)).h(thick),
                line.top(px(half - 1.0)).w_full().h(px(2.0)),
            ),
        };
        let handle = match side {
            Divider::Bottom(_) => handle.cursor_row_resize(),
            Divider::Right(_) | Divider::Left(_) => handle.cursor_col_resize(),
        };

        handle.children(dragging.then_some(line))
    }

    fn fit_split(
        &mut self,
        sizes: Layout,
        width: f32,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.settle_split(cx);
        let narrow = self.diff_column.width() == Width::Narrow;
        let mut split = self.diff_column.split;
        if self.overlay != Overlay::None && split.shows == Shows::Right {
            split.shows = Shows::Both;
        }
        let fitted = sizes.with_split(split, width);
        self.diff_column.fit(fitted.diff);
        self.diff_column
            .room(fitted.agent_roomy(split.shows, width));
        if narrow {
            split_view::host_running_editor(self, cx);
        }
        self.take_hidden_keys(window, cx);
        self.attach_visible_terminal(cx);
    }

    /// The divider can leave the window mid-drag, so the release is read from the drag itself.
    fn settle_split(&mut self, cx: &Context<'_, Self>) {
        if !cx.has_active_drag() {
            self.diff_column.dragging = false;
        }
        if self.drawers.drag == Drag::Held && !cx.has_active_drag() {
            self.drawers.drag = Drag::Idle;
            self.save_layout(cx);
        }
        if self.diff_column.unsaved() {
            self.save_layout(cx);
        }
    }

    /// A stub window never writes the real layout. Each save waits for the one before it, so the newest wins.
    fn save_layout(&mut self, cx: &Context<'_, Self>) {
        if self.stub.is_some() {
            return;
        }
        let saved = Saved {
            split: self.diff_column.split,
            sides: self.diff_column.sides,
            right: self.drawers.right,
            left: self.drawers.left,
            bottom: self.drawers.bottom,
        };
        let root = self.root.clone();
        let previous = self.diff_column.saving.take();
        self.diff_column.saving = Some(cx.background_executor().spawn(async move {
            if let Some(previous) = previous {
                previous.await;
            }
            layout_file::save(&root, saved);
        }));
    }

    /// Shows again what the right drawer held when the window last closed.
    fn reopen_right_drawer(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.overlay != Overlay::None {
            return;
        }
        match self.drawers.right.shows {
            Some(RightPanel::Requests) => self.toggle_tab(Tab::Requests, window, cx),
            Some(RightPanel::Proposals) => self.toggle_proposals(window, cx),
            None => {}
        }
        self.drawers.idle = self.overlay.is_panel();
    }

    const fn panel_idle(&self) -> bool {
        self.overlay.is_panel() && self.drawers.idle
    }

    /// A screen that covers the right drawer leaves what it holds.
    fn track_drawers(&mut self, cx: &Context<'_, Self>) {
        let shows = match self.overlay {
            Overlay::Requests => Some(RightPanel::Requests),
            Overlay::Proposals => Some(RightPanel::Proposals),
            Overlay::None => None,
            Overlay::Review | Overlay::Composer | Overlay::Tab(_) => self.drawers.right.shows,
        };
        let right = self.drawers.right.showing(shows);
        let left = self.top.as_ref().map_or(self.drawers.left, |top| {
            self.drawers.left.opened(top.drawer != Drawer::Shut)
        });
        let bottom = self.drawers.bottom.opened(self.context.fold == Fold::Open);
        if (right, left, bottom) != (self.drawers.right, self.drawers.left, self.drawers.bottom) {
            (self.drawers.right, self.drawers.left, self.drawers.bottom) = (right, left, bottom);
            self.save_layout(cx);
        }
    }

    fn unavailable(&self, what: &'static str) -> AnyElement {
        div()
            .p(px(PAD))
            .text_color(rgb(self.theme.color(Token::InkMuted).hex()))
            .child(what)
            .into_any_element()
    }

    fn diff_content(&mut self, workspace: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if let Some(panel) = panel_host::panel_area(self, workspace, cx) {
            return Some(panel);
        }
        if self
            .diff_error
            .as_ref()
            .is_some_and(|(ws, _)| ws == workspace)
        {
            return Some(self.unavailable("Diff unavailable"));
        }
        let unread = |pane: &mut DiffPane| pane.state().files().is_empty();
        if self.opening(workspace) && self.diffs.get(workspace).is_none_or(unread) {
            return Some(self.unavailable("Loading diff"));
        }
        self.diff_area(workspace, cx)
    }

    fn tab_content(&mut self, workspace: &str, cx: &Context<'_, Self>) -> AnyElement {
        if self.placement(workspace) == Placement::Full
            && let Some(area) = self.diff_content(workspace, cx)
        {
            return area;
        }
        let id = self
            .editors
            .get(workspace)
            .and_then(|stack| stack.last())
            .cloned()
            .unwrap_or_else(|| session_id(workspace, self.kind_of(workspace)));
        match self.terminals.view(&id) {
            Ok(view) => view,
            Err(message) => {
                lines_view::fault(&format!("{workspace}: {message}"));
                self.unavailable("Terminal unavailable")
            }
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
            self.diff_column.blur();
            window.focus(&self.focus, cx);
        } else if is_toggle_top(event) {
            self.toggle_top(window, cx);
        } else if let Some(overlay) = overlay_chord(event) {
            self.toggle_overlay(overlay, window, cx);
        } else if is_toggle_turns(event) {
            self.toggle_turns(window, cx);
        } else if is_toggle_perf(event) {
            self.toggle_tab(Tab::Perf, window, cx);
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
        } else {
            return false;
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
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn ask_removal(&mut self, ws: String, window: &Window, cx: &Context<'_, Self>) {
        let Some(daemon) = self.daemon.clone() else {
            self.report(format!("No server: cannot read local work in {ws}"));
            return;
        };
        if self.removals.leaving.contains_key(&ws) {
            self.notice = Some(format!("{ws} is already being removed"));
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
        let mut dialog = removal_view::dialog(&removal, &self.theme)
            .on_confirm(answer(removal.confirm.call.clone()));
        if let Some(lose) = removal.lose {
            dialog = dialog.other(lose.label, answer(lose.call));
        }
        dialog.open(&self.theme, window, cx);
    }

    fn ask_thread_write(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(ask) = self.review_diff.take_ask() else {
            return;
        };
        let shell = cx.entity().downgrade();
        let call = ask.call;
        let replying = ask.replying;
        let said = SharedString::from(ask.said);
        ConfirmDialog::new(ask.title, "Posted as you", ask.confirm)
            .body(move || div().child(said.clone()).into_any_element())
            .on_confirm(move |_, cx| {
                let replying = replying.clone();
                let _gone = shell.update(cx, |shell, cx| {
                    shell.send_thread_write(&call, replying, cx);
                });
            })
            .open(&self.theme, window, cx);
    }

    fn send_thread_write(
        &mut self,
        call: &ActionCall,
        replying: Option<String>,
        cx: &mut Context<'_, Self>,
    ) {
        let pending = match self.actions.prepare(call) {
            Ok(pending) => pending.within(REMOVAL_LIMIT),
            Err(message) => {
                self.report(message);
                cx.notify();
                return;
            }
        };
        cx.spawn(async move |this, cx| {
            let sent = cx
                .background_executor()
                .spawn(async move { pending.send() })
                .await;
            this.update(cx, |shell, cx| {
                match sent {
                    Ok(()) => shell.review_diff.wrote(replying.as_deref()),
                    Err(message) => shell.report(message),
                }
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn send_pr(&mut self, ws: &str, call: &ActionCall, cx: &Context<'_, Self>) {
        let pending = match self.actions.prepare(call) {
            Ok(pending) => pending.within(REMOVAL_LIMIT),
            Err(message) => {
                self.report(message);
                return;
            }
        };
        let ws = ws.to_owned();
        cx.spawn(async move |this, cx| {
            let sent = cx
                .background_executor()
                .spawn(async move { pending.send() })
                .await;
            this.update(cx, |shell, cx| {
                sent.map_err(|message| shell.report(message))
                    .unwrap_or_default();
                shell.read_menu(&ws, cx);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    fn send_removal(&mut self, ws: &str, call: &ActionCall, cx: &mut Context<'_, Self>) {
        let pending = match self.actions.prepare(call) {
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
    fn carry_out(&mut self, outcome: Outcome, window: &mut Window, cx: &mut Context<'_, Self>) {
        match outcome {
            Outcome::Idle | Outcome::Opened | Outcome::Tab(_) => {}
            Outcome::Quit => cx.quit(),
            Outcome::Slot(action) => {
                let shown = match action {
                    SlotAction::ShowDiff => "diff",
                    SlotAction::ShowBrowser(Backing::Window) => "browser window",
                    SlotAction::ShowBrowser(Backing::Screencast) => "browser screencast",
                };
                writeln!(std::io::stderr(), "ob-gui: slot shows {shown}").unwrap_or_default();
            }
            Outcome::Press(button) => self.press_button(&button, cx),
            Outcome::Act(call) => {
                if let Err(message) = self.actions.post(&call) {
                    self.report(message);
                }
            }
            Outcome::Remove(ws) => self.ask_removal(ws, window, cx),
            Outcome::Notice(message) => self.notice = Some(message),
            Outcome::Link(url) => cx.open_url(&url),
            Outcome::Editor(ws) => self.edit_workspace(&ws, window, cx),
            Outcome::PullRequest(ws) => self.open_pull_request(&ws, cx),
            Outcome::More => self.open_more(window, cx),
            Outcome::Menu(what) => {
                if let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) {
                    self.more_action(&ws, &what, window, cx);
                }
            }
            Outcome::Header(action) => self.header_action(action, cx),
            Outcome::Diff => self.leader_diff(window, cx),
            Outcome::Shell => self.leader_shell(window, cx),
            Outcome::TopKey { ws, key } => self.top_key(ws, key, window, cx),
        }
    }

    fn agent_pane_hidden(&self) -> bool {
        self.overlay.covers() || self.cover != Cover::None
    }

    fn drop_hidden_picker(&mut self) {
        let orchestrators = self
            .picker
            .open
            .as_ref()
            .is_some_and(|(ws, _)| ws == ORCHESTRATOR);
        let hidden = if orchestrators {
            self.overlay != Overlay::Tab(Tab::Orchestrator) || self.cover != Cover::None
        } else {
            self.agent_pane_hidden()
                || self
                    .controller
                    .workspaces()
                    .focused()
                    .is_some_and(|ws| self.diff_alone(ws))
        };
        if hidden {
            self.picker.open = None;
        }
    }

    fn leader_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let editing = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|workspace| self.over.back.contains_key(workspace));
        if self.full_diff().is_some() {
            self.close_full_diff(window, cx);
            return;
        }
        if self.agent_pane_hidden() || editing {
            self.notice = Some(format!("Leader {DIFF_KEY}: no agent pane is showing"));
            return;
        }
        self.toggle_diff(window, cx);
    }

    fn leader_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.agent_pane_hidden() {
            self.notice = Some(format!("Leader {SHELL_KEY}: no agent pane is showing"));
            return;
        }
        self.over.full = None;
        self.shell_chord(window, cx);
    }

    fn top_key(
        &mut self,
        ws: String,
        key: String,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(daemon) = self.daemon.clone().filter(|daemon| !daemon.is_down()) else {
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
                self.notice = Some(told);
                self.send_app(call, None, cx);
            }
            Pressed::Nothing(why) => self.notice = Some(why),
        }
        cx.notify();
    }

    fn open_more(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.more.open.is_some() {
            return;
        }
        self.picker.open = None;
        if self.agent_pane_hidden() {
            self.notice = Some("No agent pane is showing".to_owned());
            return;
        }
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.reveal_agent();
        self.read_menu(&ws, cx);
        let shell = cx.entity().downgrade();
        let entries: Vec<Entry> = self
            .more_rows(&ws)
            .into_iter()
            .flat_map(|row| more_entry(&ws, row, &shell))
            .collect();
        let menu = Dropped::open(&entries, &self.theme, window, cx, |shell, cx| {
            shell.more.open = None;
            cx.notify();
        });
        self.more.open = Some((ws, menu));
    }

    fn click_more(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !std::mem::take(&mut self.more.was_open) {
            self.open_more(window, cx);
        }
        cx.notify();
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.agent_pane_hidden() {
            self.notice = Some("No agent pane is showing".to_owned());
        } else if let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) {
            let held = self
                .more_rows(&ws)
                .into_iter()
                .find(|row| row.what == More::Model)
                .and_then(|row| row.reason);
            if let Some(why) = held {
                self.notice = Some(why);
            } else {
                self.reveal_agent();
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                self.more.open = None;
                self.picker.open = Some((ws, focus));
            }
        }
        cx.notify();
    }

    fn click_picker(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !std::mem::take(&mut self.picker.was_open) {
            if ws == ORCHESTRATOR {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                self.picker.open = Some((ws.to_owned(), focus));
            } else {
                self.open_picker(window, cx);
            }
        }
        cx.notify();
    }

    fn picker_press(
        &mut self,
        press: PickerPress,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some((ws, _)) = self.picker.open.as_ref() else {
            return;
        };
        let ws = ws.clone();
        let call = match press {
            PickerPress::Choose(field, value) => self
                .settings_of(&ws)
                .and_then(|settings| agent_picker::choose(&ws, settings, field, value)),
            PickerPress::GoBack => Some(agent_picker::go_back(&ws)),
            PickerPress::Close => {
                self.picker.open = None;
                self.focus_pane(window, cx);
                None
            }
        };
        match call {
            Some(call) if ws == ORCHESTRATOR => {
                self.picker.open = None;
                self.focus_overlay(window, cx);
                self.ask_orchestrator_restart(call, window, cx);
            }
            Some(call) => self.send_model(&call),
            None => {}
        }
        cx.notify();
    }

    fn usage_sender(ws: &str, cx: &Context<'_, Self>) -> OnUsage {
        let shell = cx.weak_entity();
        let ws = ws.to_owned();

        Rc::new(move |input, _, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.usage_input(&ws, input, cx));
        })
    }

    fn usage_input(&mut self, ws: &str, input: UsageInput, cx: &mut Context<'_, Self>) {
        if self.heading.usage_input(ws, input) {
            cx.notify();
        }
    }

    fn send_model(&mut self, call: &ActionCall) {
        if let Err(message) = self.actions.post(call) {
            self.report(message);
        }
    }

    fn ask_orchestrator_restart(
        &self,
        call: ActionCall,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let Some(words) = self
            .thread
            .facts
            .settings()
            .map(|settings| agent_picker::after(settings, &call))
        else {
            return;
        };
        let shell = cx.entity().downgrade();
        ConfirmDialog::new(
            format!("Restart the orchestrator on {words}?"),
            "It keeps this conversation and restarts once the current turn ends, so a pending question is answered first.",
            "Restart",
        )
        .body(|| {
            div()
                .child("Running workspaces are not affected. The new setting re-reads the context without the prompt cache, so a long session costs more.")
                .into_any_element()
        })
        .on_confirm(move |_, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.send_model(&call);
                cx.notify();
            });
        })
        .open(&self.theme, window, cx);
    }

    fn picker_button(&self, ws: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let shown = agent_picker::picker(self.settings_of(ws)?, None);
        let shell = cx.entity().downgrade();
        let owner = ws.to_owned();
        let button = Button::new("agent-model", shown.words(), &self.theme)
            .in_bar()
            .variant(Variant::Ghost)
            .icon(Lucide::ChevronDown)
            .on_click(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.click_picker(&owner, window, cx));
            });
        let pressed = cx.weak_entity();
        let own = shown.own.then(|| {
            div()
                .size(px(f32::from(space::S6)))
                .bg(rgb(self.theme.color(Token::Focus).hex()))
        });

        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(f32::from(space::S4)))
                .capture_any_mouse_down(move |_, _, cx| {
                    let _gone = pressed.update(cx, |shell, _| {
                        shell.picker.was_open = shell.picker.open.is_some();
                    });
                })
                .child(button)
                .children(own)
                .into_any_element(),
        )
    }

    fn picker_panel(&self, ws: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let (_, focus) = self.picker.open.as_ref().filter(|(open, _)| open == ws)?;
        let repo = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .and_then(|card| card.claims.first())
            .map(|claim| claim.repo.clone());
        let settings = self.settings_of(ws)?;
        let shown = if ws == ORCHESTRATOR {
            agent_picker::orchestrator(settings)
        } else {
            agent_picker::picker(settings, repo.as_deref())
        };
        let shell = cx.weak_entity();
        let on_press: agent_picker_view::OnPress = Rc::new(move |press, window, cx| {
            let _gone = shell.update(cx, |shell, cx| shell.picker_press(press, window, cx));
        });

        Some(
            deferred(
                div()
                    .absolute()
                    .top_full()
                    .right_0()
                    .child(agent_picker_view::panel(
                        &shown,
                        focus,
                        &self.theme,
                        &on_press,
                    )),
            )
            .into_any_element(),
        )
    }

    fn more_rows(&self, ws: &str) -> Vec<MoreRow> {
        let cards = self.controller.workspaces().cards();
        let Some(card) = cards.iter().find(|card| card.ws == ws) else {
            return Vec::new();
        };
        let header = self.header();
        let menu = self.top_menu.as_ref().filter(|(read, _)| read == ws);

        more_menu::rows(&Facts {
            card,
            server: self.link.state(),
            header: &header,
            settings: self.heading.settings(ws),
            menu: menu.map(|(_, menu)| menu),
            armed: more_menu::armed(self.cleanup_armed.as_ref(), ws, Instant::now()),
            under_agent: under_agent(),
        })
    }

    fn read_menu(&self, ws: &str, cx: &Context<'_, Self>) {
        let Some(daemon) = self.daemon.clone() else {
            return;
        };
        let ws = ws.to_owned();
        cx.spawn(async move |this, cx| {
            let asked = ws.clone();
            let read = cx
                .background_executor()
                .spawn(async move { more_menu::read(&daemon.within(MENU_READ), &asked) })
                .await;
            this.update(cx, |shell, cx| shell.menu_read(ws, read, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn menu_read(&mut self, ws: String, read: Result<TopMenu, String>, cx: &mut Context<'_, Self>) {
        if self.controller.workspaces().focused() == Some(ws.as_str()) {
            let shown = self.more_rows(&ws);
            let open = self.more.open.as_ref().is_some_and(|(open, _)| *open == ws);
            self.top_menu = Some((ws.clone(), read));
            let now = self.more_rows(&ws);
            drop(ws);
            self.more.stale = open && now != shown;
            cx.notify();
        }
    }

    fn more_from_menu(
        &mut self,
        ws: &str,
        what: &More,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.notice = None;
        self.more_action(ws, what, window, cx);
        if !matches!(what, More::CleanUp | More::Model) {
            self.focus_pane(window, cx);
        }
        cx.notify();
    }

    fn more_action(
        &mut self,
        ws: &str,
        what: &More,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let rows = self.more_rows(ws);
        let Some(row) = rows.into_iter().find(|row| row.what == *what) else {
            return;
        };
        if let Some(reason) = row.reason {
            let why = row.note.unwrap_or(reason);
            self.notice = Some(format!("{}: {why}", row.label));
            return;
        }
        let menu = self
            .top_menu
            .as_ref()
            .filter(|(read, _)| read == ws)
            .and_then(|(_, menu)| menu.as_ref().ok())
            .cloned();
        match what {
            More::Editor => {
                if let Some(message) = menu.and_then(|menu| open_editor(menu).err()) {
                    self.report(message);
                }
            }
            More::Terminal => {
                if let Some(message) = menu.and_then(|menu| open_terminal(&menu.dir).err()) {
                    self.report(message);
                }
            }
            More::Item => {
                let cards = self.controller.workspaces().cards();
                let url = cards.iter().find(|card| card.ws == ws).and_then(item_url);
                if let Some(url) = url {
                    cx.open_url(url);
                }
            }
            More::Button(key) => self.press_button(key, cx),
            More::Model => cx.defer_in(window, Self::open_picker),
            More::Restart => {
                let outcome = self.controller.restart_of(ws);
                self.carry_out(outcome, window, cx);
            }
            More::Ready => match pr_merge::draft_call(&self.header()) {
                Ok(call) => {
                    if let Err(message) = self.actions.post(&call) {
                        self.report(message);
                    }
                }
                Err(reason) => self.notice = Some(reason.to_owned()),
            },
            More::Pr(act) => {
                let call = menu
                    .ok_or_else(|| "Reading\u{2026}".to_owned())
                    .and_then(|menu| more_menu::pr_call(&self.header(), &menu, *act));
                match call {
                    Ok(call) => self.send_pr(ws, &call, cx),
                    Err(why) => self.notice = Some(why),
                }
            }
            More::Freeze => {
                let outcome = self.controller.freeze_of(ws);
                self.carry_out(outcome, window, cx);
            }
            More::CleanUp => self.clean_up_press(ws, window, cx),
        }
    }

    fn clean_up_press(&mut self, ws: &str, window: &Window, cx: &mut Context<'_, Self>) {
        if more_menu::armed(self.cleanup_armed.as_ref(), ws, Instant::now()) {
            self.cleanup_armed = None;
            if let Err(message) = self.actions.post(&cleanup_call(ws)) {
                self.report(message);
            }
            return;
        }
        self.cleanup_armed = Some((ws.to_owned(), Instant::now()));
        self.notice = Some(format!("Press Clean up again to remove {ws}"));
        cx.defer_in(window, Self::open_more);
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
        let offered = self.overlay == Overlay::None
            && self.splittable().as_deref() == Some(ws)
            && self.placement(ws) != Placement::Full
            && (side == Side::Right || self.diff_column.header == HeaderRoom::Roomy);

        if offered {
            self.side_buttons(side, cx)
        } else {
            Vec::new()
        }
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
                .diff_column
                .sides
                .side_of(Content::Claude)
                .unwrap_or(Side::Left)
        });
        let claude = side.is_none_or(|side| self.diff_column.sides.of(side) == Content::Claude);
        if self.more.open.as_ref().is_some_and(|(open, _)| open != ws) {
            self.more.open = None;
        }
        if self
            .picker
            .open
            .as_ref()
            .is_some_and(|(open, _)| open != ws)
        {
            self.picker.open = None;
        }
        let shell = cx.entity().downgrade();
        let button = IconButton::new("more", Lucide::Ellipsis, "More", &self.theme).on_click(
            move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| {
                    shell.click_more(window, cx);
                });
            },
        );
        let pressed = cx.weak_entity();
        let button = div()
            .capture_any_mouse_down(move |_, _, cx| {
                let _gone = pressed.update(cx, |shell, _| {
                    shell.more.was_open = shell.more.open.is_some();
                });
            })
            .child(button);
        let heading = if claude && self.shows_agent(ws) {
            let cards = self.controller.workspaces().cards();
            let card = cards.iter().find(|card| card.ws == ws);
            self.heading
                .of(
                    ws,
                    card.map_or(&[], |card| &card.claims),
                    card.map(|card| &card.face),
                )
                .element(
                    &self.theme,
                    self.picker_button(ws, cx),
                    &Self::usage_sender(ws, cx),
                )
        } else {
            div()
                .flex_1()
                .children(anchor.then(|| ws.to_owned()))
                .into_any_element()
        };
        let buttons = side.map_or_else(Vec::new, |side| self.header_buttons(ws, side, cx));
        let menus = anchor.then(|| {
            div()
                .relative()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .child(button)
                .children(
                    self.more
                        .open
                        .as_ref()
                        .map(|(_, menu)| menu.hanging(&self.theme)),
                )
                .children(self.picker_panel(ws, cx))
        });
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
            .children(buttons)
            .children(menus);

        PaneFrame::new(&self.theme, header, content)
            .keyboard(keyboard)
            .into_any_element()
    }

    fn header(&self) -> Header {
        self.top
            .as_ref()
            .map_or_else(Header::default, |top| top.host.header())
    }

    fn header_entries(&self) -> Vec<HeaderEntry> {
        let header = self.header();
        let focused = self.controller.panel_workspace().is_some();

        HeaderAction::ALL
            .into_iter()
            .map(|action| HeaderEntry {
                action,
                reason: if focused {
                    self.header_refusal(action, &header)
                } else {
                    Some(palette_model::NO_WORKSPACE)
                },
            })
            .collect()
    }

    fn header_action(&mut self, action: HeaderAction, cx: &Context<'_, Self>) {
        let header = self.header();
        if let Some(reason) = self.header_refusal(action, &header) {
            self.notice = Some(reason.to_owned());
            return;
        }
        let url = pr_header::lead(&header).map(|pr| pr.url.clone());
        self.close_peek();
        if matches!(
            action,
            HeaderAction::Details | HeaderAction::Merge | HeaderAction::FailedLog
        ) {
            self.over.full = None;
        }
        match action {
            HeaderAction::Details => {
                if let Some(top) = self.top.as_mut() {
                    self.apps.close();
                    top.details_open = !top.details_open;
                    top.checks_open = false;
                    top.log = top.log.take().filter(|_| !top.details_open);
                }
            }
            HeaderAction::CopyLink => {
                if let Some(url) = url {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                }
            }
            HeaderAction::Open => {
                if let Some(url) = url {
                    cx.open_url(&url);
                }
            }
            HeaderAction::Merge => self.merge_press(&header, cx),
            HeaderAction::FailedLog => self.show_log(&header, cx),
            HeaderAction::Apps => self.toggle_apps(cx),
        }
    }

    fn header_refusal(&self, action: HeaderAction, header: &Header) -> Option<&'static str> {
        action.blocked(header, self.merge_refusal()).or_else(|| {
            let down = self.daemon.as_ref().is_none_or(Daemon::is_down);
            (action == HeaderAction::FailedLog && down).then_some(DOWN)
        })
    }

    fn toggle_apps(&mut self, cx: &Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.apps.toggle(&workspace) {
            if let Some(top) = self.top.as_mut() {
                top.details_open = false;
                top.checks_open = false;
                top.log = None;
            }
            self.read_view(ViewKey::Apps, cx);
            self.read_view(ViewKey::Procs, cx);
        }
    }

    fn press_app(&self, row: &apps_menu::Row, cx: &Context<'_, Self>) {
        let verb = row.toggle.label();
        self.send_app(row.call(), Some((verb, row.clone())), cx);
    }

    fn send_app(
        &self,
        call: ActionCall,
        row: Option<(&'static str, apps_menu::Row)>,
        cx: &Context<'_, Self>,
    ) {
        let mut actions = Actions::new(self.root.clone(), self.daemon.clone());
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move {
                    actions
                        .prepare(&call)
                        .and_then(|pending| pending.within(APP_LIMIT).send())
                })
                .await;
            this.update(cx, |shell, cx| shell.app_pressed(row.as_ref(), done, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn app_pressed(
        &mut self,
        row: Option<&(&'static str, apps_menu::Row)>,
        done: Result<(), String>,
        cx: &mut Context<'_, Self>,
    ) {
        if let Err(refusal) = done {
            match row.filter(|_| self.open_tab() == Some(Tab::Running)) {
                Some((verb, row)) => self.running.model.failed(verb, row, &refusal),
                None => self.notice = Some(refusal),
            }
        }
        self.read_view(ViewKey::Apps, cx);
        cx.notify();
    }

    fn show_log(&mut self, header: &Header, cx: &Context<'_, Self>) {
        let (Some(target), Some(daemon), Some(top)) =
            (pr_log::target(header), &self.daemon, self.top.as_mut())
        else {
            return;
        };
        top.details_open = false;
        top.checks_open = false;
        self.apps.close();
        let source = Source::Checks(target.clone());
        top.log = Some(PrLog::loading(source.clone()));
        let daemon = daemon.within(pr_log::LIMIT);
        cx.spawn(async move |this, cx| {
            let body = target.body();
            let state = cx
                .background_executor()
                .spawn(async move { pr_log::read(daemon.call_with("POST", pr_log::PATH, &body)) })
                .await;
            this.update(cx, |shell, cx| shell.log_read(&source, state, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn log_read(&mut self, source: &Source, state: pr_log::State, cx: &mut Context<'_, Self>) {
        let shown = self.top.as_mut().and_then(|top| top.log.as_mut());
        if let Some(log) = shown.filter(|log| log.source == *source) {
            log.state = state;
            if matches!(source, Source::App { .. }) {
                log.scroll.scroll_to_bottom();
            }
            cx.notify();
        }
    }

    fn show_app_log(&mut self, row: &apps_menu::Row, cx: &Context<'_, Self>) {
        let Some(top) = self.top.as_mut() else {
            return;
        };
        let source = Source::App {
            label: row.label.clone(),
            path: row.log.clone(),
        };
        top.details_open = false;
        top.checks_open = false;
        top.log = Some(PrLog::loading(source.clone()));
        self.apps.close();
        let path = row.log.clone();
        cx.spawn(async move |this, cx| {
            let state = cx
                .background_executor()
                .spawn(async move { app_log::read(&path) })
                .await;
            this.update(cx, |shell, cx| shell.log_read(&source, state, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn close_log(&mut self) -> bool {
        self.top.as_mut().and_then(|top| top.log.take()).is_some()
    }

    fn merge_refusal(&self) -> Option<&'static str> {
        pr_merge::refusal(self.link.state(), under_agent())
    }

    fn merge_press(&mut self, header: &Header, cx: &Context<'_, Self>) {
        let Ok(target) = pr_merge::target(header) else {
            return;
        };
        let Some(target) = self.merges.press(target, Instant::now()) else {
            return;
        };
        let (mut actions, call) = (
            merge_actions(&self.root, self.settings.sock.as_deref()),
            target.call(),
        );
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { actions.post(&call) })
                .await;
            this.update(cx, |shell, cx| shell.merge_done(&target, done, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn merge_done(
        &mut self,
        target: &MergeTarget,
        done: Result<(), String>,
        cx: &mut Context<'_, Self>,
    ) {
        self.merges.finished(target, done.is_ok());
        if let Err(refusal) = done {
            self.notice = Some(refusal);
        }
        cx.notify();
    }

    /// The shell first, as a tab with no terminal takes no focus of its own.
    fn leave_panel(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        window.focus(&self.focus, cx);
        self.focus_pane(window, cx);
    }

    fn toggle_fold(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.context.fold = self.context.fold.toggled();
        if self.context.fold == Fold::Open {
            return;
        }
        let typing = self.context.filter.focus_handle(cx).is_focused(window);
        self.focus_top(false);
        if typing {
            self.leave_panel(window, cx);
        }
    }

    fn header_press(&mut self, press: Press, window: &mut Window, cx: &mut Context<'_, Self>) {
        match press {
            Press::Collapse => self.toggle_fold(window, cx),
            Press::Toggle => self.header_action(HeaderAction::Details, cx),
            Press::Merge => self.header_action(HeaderAction::Merge, cx),
            Press::FailedLog => self.header_action(HeaderAction::FailedLog, cx),
            Press::CloseLog => {
                self.close_log();
            }
            Press::Close => {
                if let Some(top) = self.top.as_mut().filter(|top| !top.over_details) {
                    top.details_open = false;
                }
            }
            Press::OverChecks => {
                let apps_shown = self.apps.is_shown();
                let Some(top) = self.top.as_mut().filter(|top| {
                    !(apps_shown || top.checks_open || top.details_open || top.log.is_some())
                }) else {
                    return;
                };
                top.checks_open = true;
            }
            Press::CloseChecks => {
                if let Some(top) = self.top.as_mut() {
                    top.checks_open = false;
                }
            }
            Press::OverDetails(over) => {
                if let Some(top) = self.top.as_mut() {
                    top.over_details = over;
                }
                return;
            }
            Press::Open(url) => cx.open_url(&url),
            Press::Copy(url) => cx.write_to_clipboard(ClipboardItem::new_string(url)),
            Press::Apps => self.header_action(HeaderAction::Apps, cx),
            Press::CloseApps => {
                self.apps.close_from_outside();
            }
            Press::OverApps(over) => {
                self.apps.hover(over);
                return;
            }
            Press::App(row) => self.press_app(&row, cx),
            Press::AppLog(row) => self.show_app_log(&row, cx),
            Press::Indicator(act) => self.peek_indicator(act, cx),
        }
        cx.notify();
    }

    /// The view the open indicator popover lists.
    fn peeked_view(&self) -> Option<ViewKey> {
        self.top.as_ref()?.indicators.wanted()
    }

    /// True when a popover was showing.
    fn close_peek(&mut self) -> bool {
        let open = self.peeked_view().is_some();
        if let Some(top) = self.top.as_mut() {
            top.indicators = indicators::Watch::default();
        }

        open
    }

    fn reread_peek(&self, cx: &Context<'_, Self>) {
        if let Some(key) = self.peeked_view() {
            self.read_view(key, cx);
        }
    }

    fn peek_indicator(&mut self, act: indicators_view::Act, cx: &Context<'_, Self>) {
        let Some(top) = self.top.as_mut() else {
            return;
        };
        let ws = top.host.ws().to_owned();
        if matches!(act, indicators_view::Act::Press(_)) {
            top.details_open = false;
            top.log = None;
            self.apps.close_from_outside();
        }
        let before = top.indicators.wanted();
        top.indicators = std::mem::take(&mut top.indicators).changed(&ws, |peek| match act {
            indicators_view::Act::Press(kind) => peek.pressed(kind),
            indicators_view::Act::OverButton(kind, over) => peek.over_button(kind, over),
            indicators_view::Act::OverPanel(over) => peek.over_panel(over),
            indicators_view::Act::PressedOutside => peek.pressed_outside(),
        });
        let after = top.indicators.wanted();
        if let Some(key) = after.filter(|key| before.as_ref() != Some(key)) {
            self.read_view(key, cx);
        }
    }

    fn header_bar(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let workspace = self.controller.workspaces().focused()?;
        let top = self.top.as_ref().filter(|top| top.host.ws() == workspace)?;
        let shell = cx.weak_entity();
        let on_press: OnPress = Rc::new(move |press, window, cx| {
            shell
                .update(cx, |shell, cx| shell.header_press(press, window, cx))
                .unwrap_or_default();
        });

        let header = top.host.header();
        let failed_log = pr_log::target(&header).is_some();
        let merge = self
            .merges
            .button(&header, Instant::now(), self.merge_refusal())
            .map(|button| MergeButton {
                label: button.label,
                disabled: button.disabled,
            });

        let menu = self.apps.menu(workspace);
        let uses = self.apps.uses(workspace);
        let fallback = top.host.headline().unwrap_or_else(|| workspace.to_owned());
        let face = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == workspace)
            .map_or_default(|card| card.face.clone());
        let peek = top.indicators.shown(workspace);
        let bar = Bar {
            indicators: indicators::indicators(&face),
            peek: peek.as_ref().map(|(kind, body)| (*kind, body)),
            open: top.details_open,
            graph_at: top.checks_open.then(status_bar::epoch_ms),
            collapsed: self.context.fold == Fold::Folded,
            fallback: Some(&fallback),
            merge,
            failed_log,
            log: top.log.as_ref(),
            apps: AppsBar {
                menu: &menu,
                uses: uses.as_deref(),
                open: self.apps.is_open(workspace),
                down: self.daemon.as_ref().is_none_or(Daemon::is_down),
                note: self.apps.note(&menu),
            },
        };
        Some(pr_header_view::header(&header, bar, &self.theme, &on_press))
    }

    /// Taken before any pane so a focused terminal never sees them; true when the key was part of the chord.
    fn on_leader(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.overlay.covers() {
            return false;
        }
        let key = key_of(&event.keystroke);
        let Some(outcome) = self.controller.leader_press(&key) else {
            return false;
        };
        self.notice = None;
        self.carry_out(outcome, window, cx);

        true
    }

    fn panel_left(&self) -> bool {
        self.overlay.is_panel() && (self.top_focused || self.turns_focused()) || self.panel_idle()
    }

    fn panel_wants_escape(&self) -> bool {
        !self.panel_left()
            && match self.overlay {
                Overlay::Requests => self.requests.wants_escape(),
                Overlay::Proposals => self.proposals.wants_escape(),
                Overlay::None | Overlay::Review | Overlay::Composer | Overlay::Tab(_) => false,
            }
    }

    fn on_log_escape(&mut self, event: &KeyDownEvent) -> bool {
        !self.overlay.covers()
            && !self.panel_wants_escape()
            && self.cover == Cover::None
            && self.full_diff().is_none()
            && key_of(&event.keystroke).name == "escape"
            && (self.close_peek()
                || self.apps.close_for(self.controller.workspaces().focused())
                || self.close_log())
    }

    fn work_filter_field(window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tickets"));
        cx.subscribe_in(
            &field,
            window,
            |shell, field, event, window, cx| match event {
                InputEvent::Change => {
                    let text = field.read(cx).value();
                    shell.tabs.work().set_filter(&text);
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => window.focus(&shell.focus, cx),
                InputEvent::Focus | InputEvent::Blur => {}
            },
        )
        .detach();

        field
    }

    fn top_filter_field(window: &mut Window, cx: &mut Context<'_, Self>) -> Entity<InputState> {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tickets"));
        cx.subscribe_in(&field, window, |shell, _, event, window, cx| {
            shell.top_filter_event(event, window, cx);
        })
        .detach();

        field
    }

    fn top_filter_event(
        &mut self,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match event {
            InputEvent::Focus => self.focus_top(true),
            InputEvent::Blur => self.release_top(window, cx),
            InputEvent::Change | InputEvent::PressEnter { .. } => {}
        }
        let text = self.context.filter.read(cx).value();
        let Some(top) = self.top.as_mut() else {
            return;
        };
        match event {
            InputEvent::Change => top.host.set_filter(&text),
            InputEvent::PressEnter { .. } => window.focus(&self.focus, cx),
            InputEvent::Focus => top.host.start_filter(),
            InputEvent::Blur => top.host.end_filter(),
        }
        cx.notify();
    }

    /// A blur that went to neither the shell nor back to the field takes the panel's keys along.
    fn release_top(&mut self, window: &Window, cx: &Context<'_, Self>) {
        let kept = self.focus.is_focused(window)
            || self.context.filter.focus_handle(cx).is_focused(window);
        if !kept {
            self.focus_top(false);
        }
    }

    /// Escape in any filter field; true when one took it.
    fn leave_filter(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        self.leave_work_filter(keystroke, window, cx)
            || self.leave_levels(keystroke, window, cx)
            || self.leave_perf_filter(keystroke, window, cx)
            || self.leave_top_filter(keystroke, window, cx)
    }

    /// Escape leaves the field and keeps its text, as it does when the pane takes the keys.
    fn leave_top_filter(
        &self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let typing = self.context.filter.focus_handle(cx).is_focused(window);
        if !typing || keystroke.key != "escape" {
            return false;
        }
        window.focus(&self.focus, cx);
        cx.notify();

        true
    }

    fn hand_to_filter(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top.as_ref().is_some_and(|top| top.host.editing()) {
            self.sync_top_filter(window, cx);
            let field = self.context.filter.focus_handle(cx);
            window.focus(&field, cx);
            // Or the key that asked for the field is typed into it.
            cx.stop_propagation();
        }
    }

    /// The pane asked for its filter, or changed it under the field.
    fn sync_top_filter(&self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(top) = self.top.as_ref() else {
            return;
        };
        let text = top.host.filter().to_owned();
        let focused = self.context.filter.focus_handle(cx).is_focused(window);
        let typed = self.context.filter.read(cx).value().to_string();
        if !focused && typed != text {
            self.context
                .filter
                .update(cx, |field, cx| field.set_value(text, window, cx));
        }
    }

    fn click_top(&mut self, click: Click, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(top) = self.top.as_mut() {
            top.host.click(click);
        }
        // The clicked control holds the focus, where the shell hears no key.
        if self.top_focused {
            window.focus(&self.focus, cx);
        } else {
            self.leave_panel(window, cx);
        }
        cx.notify();
    }

    /// The panel under the header takes only what it shows, and nothing when folded.
    fn fit_top(&self, sizes: Layout) -> Layout {
        let wanted = self
            .top
            .as_ref()
            .filter(|_| self.context.fold == Fold::Open)
            .map_or(0.0, |top| {
                let steps = self
                    .header()
                    .card
                    .and_then(|card| card.steps)
                    .map_or(0, |steps| steps.rows.len());

                f32::from(top_view::height(top.host.extent(), steps)) + TOP_BORDER
            });

        Layout {
            top: sizes.top.min(wanted),
            ..sizes
        }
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
        let typing = self.overlay == Overlay::Tab(Tab::Perf)
            && self.perf_widgets.filter.focus_handle(cx).is_focused(window);
        if !typing || !matches!(keystroke.key.as_str(), "escape" | "enter") {
            return false;
        }
        if keystroke.key == "escape" {
            self.tabs.perf().set_filter("");
            self.sync_perf_filter(window, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();

        true
    }

    fn leave_work_filter(
        &mut self,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let typing = self.overlay == Overlay::Tab(Tab::Work)
            && self.work_filter.focus_handle(cx).is_focused(window);
        if !typing || keystroke.key != "escape" {
            return false;
        }
        self.work_filter
            .update(cx, |field, cx| field.set_value("", window, cx));
        self.tabs.work().set_filter("");
        window.focus(&self.focus, cx);
        cx.notify();

        true
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.leave_filter(&event.keystroke, window, cx) {
            return;
        }
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let key = key_of(keystroke);
        if self.write_question(&key, keystroke.key_char.as_deref(), cx) {
            cx.notify();
            return;
        }
        if self.write_comment(&key, keystroke.key_char.as_deref()) {
            self.ask_thread_write(window, cx);
            cx.notify();
            return;
        }
        if is_help(keystroke) && !self.typing() {
            self.show_shortcuts();
            self.shortcuts_by_key = true;
            cx.notify();
            return;
        }
        if self.cover == Cover::Gallery && key.name == "escape" {
            self.cover = Cover::None;
            cx.notify();
            return;
        }
        if self.controller.prompt().is_some() {
            self.press_list(&key, keystroke.key_char.as_deref(), window, cx);
            return;
        }
        if self.thread_key(&key, keystroke, window, cx) {
            return;
        }
        if self.root_prompted() && self.root_key(&key, keystroke.key_char.as_deref(), window, cx) {
            cx.notify();
            return;
        }
        if panel_host::panel_key(self, &key, cx) {
            cx.notify();
            return;
        }
        if let Some(workspace) = self.full_diff().map(str::to_owned) {
            self.full_diff_key(&workspace, &key, window, cx);
            cx.notify();
            return;
        }
        if self.overlay == Overlay::Composer
            && self.composer_key(&key, keystroke.key_char.as_deref(), cx)
        {
            cx.notify();
            return;
        }
        if self.overlay == Overlay::Review
            && self.review_key(&key, keystroke.key_char.as_deref(), window, cx)
        {
            cx.notify();
            return;
        }
        let panel_left = self.panel_left();
        if self.overlay == Overlay::Proposals
            && !panel_left
            && self.proposals_key(&key, keystroke.key_char.as_deref(), window, cx)
        {
            cx.notify();
            return;
        }
        if let Some(tab) = self.open_tab()
            && !panel_left
            && self.tab_key(tab, keystroke, window, cx)
        {
            cx.notify();
            return;
        }
        if self.route_to_turns(&key, window, cx) {
            cx.notify();
            return;
        }
        if self.route_to_top(&key) {
            self.hand_to_filter(window, cx);
            cx.notify();
            return;
        }
        if self.column_diff_key(&key, window, cx) {
            cx.notify();
            return;
        }
        self.press_list(&key, keystroke.key_char.as_deref(), window, cx);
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
        if self.open_tab().is_some() || self.overlay.is_panel() {
            return false;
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
    fn press_list(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.notice = None;
        if (self.overlay == Overlay::None || self.panel_idle())
            && self.cover == Cover::None
            && let Some(outcome) = self.controller.start_suggested(key, &self.list_state)
        {
            self.carry_out(outcome, window, cx);
            cx.notify();
            return;
        }
        self.controller
            .set_list_keyboard(self.list_has_keyboard(window));
        let outcome = self.controller.press(key, text);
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
            && !self.top_focused
            && !self.turns_focused()
            && self.diff_workspace().is_none()
            && self.controller.prompt().is_none()
        {
            self.focus_tab(window, cx);
        }
        cx.notify();
    }

    /// Renders are counted for `hold` after `SETTLE`, then the counts print, the visit rounds run and the window quits.
    fn bench_timeline(hold: Duration, window: &Window, cx: &Context<'_, Self>) -> Task<()> {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this.update(cx, |shell, _| shell.stats.settle()).is_err() {
                return;
            }
            let before = Usage::now();
            cx.background_executor().timer(hold).await;
            let idle_cpu_ms = Usage::now().cpu_ms.saturating_sub(before.cpu_ms);
            if this.update(cx, |shell, _| shell.stats.freeze()).is_err() {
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
            self.stats.report(),
            Usage::now().anon_kib
        )
        .unwrap_or_default();
        let listed = self.controller.workspaces().cards();

        (
            self.options.visit_rounds,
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
            .update(cx, |shell, _| (Usage::now(), shell.stats.renders()))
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
                shell.stats.renders().saturating_sub(renders),
                shell.stats.p95_micros_since(renders),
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
                    .stub
                    .as_ref()
                    .is_some_and(|stub| stub.scenario() == Scenario::Bench)
            })
            .map_err(drop)?;
        if !bench {
            return Ok(());
        }
        this.update(cx, |shell, _| shell.terminals.keep_up_to(BENCH_TERMINALS))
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
                    shell.terminals.live(),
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
            .update(cx, |shell, _| (Usage::now(), shell.stats.renders()))
            .map_err(drop)?;
        cx.background_executor().timer(hold).await;
        this.update(cx, |shell, _| {
            writeln!(
                std::io::stderr(),
                "cursor_idle_renders={} cursor_idle_cpu_ms={}",
                shell.stats.renders().saturating_sub(renders),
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
                    let start = (Usage::now(), shell.stats.renders());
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
                    shell.stats.renders().saturating_sub(renders),
                    shell.stats.p95_micros_since(renders),
                    usage.anon_kib
                )
                .unwrap_or_default();
            })
            .map_err(drop)?;
        }

        Ok(())
    }

    fn open_stub_screen(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let screen = self
            .stub
            .as_ref()
            .and_then(|stub| stub.scenario().opens())
            .and_then(Tab::from_name);
        if let Some(tab) = screen {
            self.toggle_tab(tab, window, cx);
        }
    }

    fn prepare_frame(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.dialog = if window.has_active_dialog(cx) {
            Dialog::Open
        } else {
            Dialog::Closed
        };
        self.drop_hidden_picker();
        if self.reported && !self.list_has_keyboard(window) {
            self.controller.stop_peeking();
        }
        if !self.reported {
            self.reported = true;
            self.open_stub_screen(window, cx);
            let started = self.started;
            let options = self.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
            window.focus(&self.focus, cx);
            cx.on_blur(&self.focus, window, |shell, _, cx| {
                shell.focus_turns(false);
                shell.diff_column.blur();
                cx.notify();
            })
            .detach();
            self.reopen_right_drawer(window, cx);
            if let Some(seconds) = options.idle_seconds {
                self.bench = Some(Self::bench_timeline(
                    Duration::from_secs(seconds),
                    window,
                    cx,
                ));
            }
        }
        self.close_finished_editor(window, cx);
        panel_host::settle_panel_keyboard(self, window, cx);
        // Many paths change the overlay, so the screen is read once a frame, before anything is sized.
        self.sync_top(cx);
        let title = self.controller.workspaces().title();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            f32::from(viewport.height),
            self.section.list_width,
            self.section.top_height,
            self.controller.column_shown(),
        );
        self.sync_top_filter(window, cx);
        let sizes = self.fit_top(sizes);
        let above = self.beside_pane(sizes, f32::from(viewport.width), f32::from(viewport.height));
        self.track_drawers(cx);
        let left = self.left_fit(sizes, f32::from(viewport.width)).beside();
        self.fit_split(sizes, f32::from(viewport.width) - left, window, cx);
        self.load_column(cx);
        if let Some(workspace) = self.diff_on_screen()
            && let shown = if self.full_diff() == Some(workspace.as_str()) {
                Placement::Full
            } else {
                self.placement(&workspace)
            }
            && let Some(pane) = self.diffs.get(&workspace)
        {
            let width = if shown == Placement::Column {
                px(self.diff_column.px)
            } else {
                window.viewport_size().width
            };
            pane.resized(Size {
                width: u32::from(width),
                height: u32::from(window.viewport_size().height)
                    .saturating_sub(u32::from(size::TITLE_BAR))
                    .saturating_sub(u32::from(size::PANE_HEADER))
                    .saturating_sub(u32::from(header_height(shown)))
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
            self.notice = None;
        }
    }

    /// Requests and proposals: beside the pane, or in its place when both cannot fit.
    fn right_fit(&self, sizes: Layout, width: f32) -> Fit {
        if !self.overlay.is_panel() {
            return Fit::Hidden;
        }
        let whole = self.overlay == Overlay::Proposals && self.proposals.whole();
        let default = if whole { sizes.wide } else { sizes.panel };
        let area = width - sizes.sidebar;

        fit(
            self.drawers.right.width(default, area, whole),
            f32::from(size::RIGHT_DRAWER_MIN),
            area - f32::from(size::SPLIT_AGENT_MIN),
            !self.panel_left(),
        )
    }

    /// The turns, in what the right drawer leaves.
    fn left_fit(&self, sizes: Layout, width: f32) -> Fit {
        let drawer = self.top.as_ref().map_or(Drawer::Shut, |top| top.drawer);
        if drawer == Drawer::Shut || self.right_fit(sizes, width) == Fit::Over {
            return Fit::Hidden;
        }
        let (taken, keep) = self.left_room(sizes, width);
        let area = width - sizes.sidebar - taken;

        fit(
            self.drawers
                .left
                .size
                .unwrap_or_else(|| f32::from(size::LEFT_DRAWER)),
            f32::from(size::LEFT_DRAWER_MIN),
            area - f32::from(keep),
            drawer == Drawer::Focused,
        )
    }

    /// What the turns share the main area with: the right drawer's width, and what stays for
    /// the pane and, while it is shown, the diff column.
    fn left_room(&self, sizes: Layout, width: f32) -> (f32, u16) {
        let taken = self.right_fit(sizes, width).beside();
        let drawn = !self.overlay.is_panel()
            && self.controller.workspaces().focused().is_some_and(|ws| {
                self.diff_column.split.shows != Shows::Left
                    && (self.diff_column.width() == Width::Narrow
                        || self.diff_column.shown(ws, Width::Wide) == Placement::Column)
            });
        let column = sizes
            .with_split(self.diff_column.split, width - taken)
            .diff
            .filter(|_| drawn);
        let keep = column.map_or(size::SPLIT_AGENT_MIN, |_| {
            size::SPLIT_AGENT_MIN + size::SPLIT_DIFF_MIN
        });

        (taken, keep)
    }

    /// The top pane, under the pane, leaving the terminal its rows.
    fn bottom_fit(&self, sizes: Layout, height: f32) -> Fit {
        if self.top.is_none() || self.context.fold == Fold::Folded {
            return Fit::Hidden;
        }
        let want = self.drawers.bottom.size.unwrap_or(sizes.top);
        if want <= 0.0 {
            return Fit::Hidden;
        }

        fit(
            want,
            want.min(f32::from(size::BOTTOM_DRAWER_MIN)),
            height - self.around_bottom(),
            self.top_focused,
        )
    }

    /// The window's height that the bottom drawer may not take.
    fn around_bottom(&self) -> f32 {
        let chrome = size::TITLE_BAR + size::STATUS_BAR + size::PANE_HEADER + size::MIN_TERMINAL;

        f32::from(chrome)
            + f32::from(pr_header::height(&self.header()))
            + summary_height()
            + self.banner_height()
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
    fn beside_pane(&self, sizes: Layout, width: f32, height: f32) -> f32 {
        if self.top.is_none() || self.full_diff().is_some() {
            return 0.0;
        }
        let summary = match self.left_fit(sizes, width) {
            Fit::Beside(_) | Fit::Over => 0.0,
            Fit::Hidden => summary_height(),
        };

        f32::from(pr_header::height(&self.header()))
            + summary
            + self.banner_height()
            + self.bottom_fit(sizes, height).beside()
    }

    fn list_status(&self) -> Option<impl IntoElement + use<'_>> {
        let empty = self.controller.workspaces().cards().is_empty();
        let text = match workspace_list::shown(&self.list_state, empty, self.controller.restore())?
        {
            Shown::Failed(_) => "Workspaces unavailable",
            Shown::NoWorkspaces => empty_state::LIST_HINT,
            Shown::Loading | Shown::Restoring(_) => return None,
        };

        Some(
            div()
                .p(px(PAD))
                .text_color(rgb(self.theme.color(Token::InkMuted).hex()))
                .child(text),
        )
    }

    /// No pane, overlay (a tab is one), cover or palette has it.
    fn list_has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
            && !self.top_focused
            && !self.turns_focused()
            && (self.overlay == Overlay::None || self.panel_idle())
            && self.cover == Cover::None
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
        if self.controller.peek(true).is_none() {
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
            self.list_scroll
                .scroll_to_item(index.saturating_add(usize::from(self.list_caption().is_some())));
        }
    }

    /// Shows its cursor only while it has the keyboard.
    fn workspace_list(&self, window: &Window, cx: &Context<'_, Self>) -> AnyElement {
        let keyboard = self.list_has_keyboard(window);
        let covered = self.cover != Cover::None || self.dialog == Dialog::Open;

        let view = workspace_list::View {
            keyboard,
            compact: self.controller.compact(),
            caption: self.list_caption(),
            grouped: self.controller.arrangement().grouping.is_some(),
            peek: self.controller.peek(keyboard).filter(|_| !covered),
            scroll: &self.list_scroll,
            leaving: &self.removals.leaving,
        };

        workspace_list::list(
            self.controller.workspaces(),
            self.controller.restore(),
            &view,
            &self.theme,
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
        self.notice = None;
        self.focus_top(false);
        self.focus_turns(false);
        let outcome = self.controller.run_on(ws, action);
        // A removal waits for its second key, which the list must hear, not an overlay.
        let confirms = self.controller.awaiting_confirm();
        self.carry_out(outcome, window, cx);
        self.sync_top(cx);
        if confirms {
            self.overlay = Overlay::None;
            window.focus(&self.focus, cx);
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
        if self.over.back.contains_key(ws) {
            self.notice = Some("Close the open editor first".to_owned());
            return;
        }
        self.overlay = Overlay::None;
        let full = self.placement(ws) == Placement::Full;
        if full {
            self.diff_column.close_full(ws);
        }
        let started = self.start_editor(ws, (path, line), window, cx);
        if full && started {
            let back = DiffReturn {
                pane: true,
                full: false,
            };
            self.over.back.insert(ws.to_owned(), back);
        } else if full {
            self.diff_column.open_full(ws);
        }
    }

    fn open_pull_request(&mut self, ws: &str, cx: &Context<'_, Self>) {
        let url = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| card.ws == ws)
            .and_then(pull_request)
            .and_then(|(repo, number)| self.tabs.url_of(repo, number));
        match url {
            Some(url) => cx.open_url(url),
            None => self.notice = Some(format!("No PR address for {ws}")),
        }
    }

    fn click_sidebar_toggle(&mut self, cx: &mut Context<'_, Self>) {
        // The click drops the chord, so its prompt is over.
        if self.controller.awaiting_button() {
            self.notice = None;
        }
        self.controller.toggle_sidebar();
        cx.notify();
    }

    fn sidebar_toggle(&self, cx: &Context<'_, Self>) -> IconButton {
        let (icon, action) = if self.controller.collapsed() {
            (Lucide::PanelLeftOpen, "Expand sidebar")
        } else {
            (Lucide::PanelLeftClose, "Collapse sidebar")
        };
        let shell = cx.entity().downgrade();

        IconButton::new("sidebar-toggle", icon, action, &self.theme).on_click(move |_, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.click_sidebar_toggle(cx);
            });
        })
    }

    /// A glyph stands for the note the full sidebar spells out. The Orchestrator spells it out beside the pane and has no
    /// list to expand.
    fn rail_column(&self, orchestrating: bool, cx: &Context<'_, Self>) -> Div {
        let pointer = list_pointer(cx, self.listed_pull_requests(), self.link.state());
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
            .notice
            .as_ref()
            .filter(|_| !orchestrating && !self.controller.awaiting_button());
        let problem = note.map(|message| {
            let glyph = div().child(
                Icon::new(Lucide::MessageSquare)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(rgb(self.theme.color(Token::InkMuted).hex())),
            );

            Tooltip::new("rail-problem", message.clone(), glyph, &self.theme)
        });

        div()
            .w(px(f32::from(size::RAIL)))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .items_center()
            .border_r_1()
            .border_color(rgb(self.theme.color(Token::Line).hex()))
            .children(problem)
            .child(div().flex_1().min_h_0().w_full().child(rail::plates(
                self.controller.workspaces(),
                &self.theme,
                &pick,
                &pointer,
                rail::Marks {
                    restore: self.controller.restore(),
                    leaving: &self.removals.leaving,
                },
            )))
            .children((!orchestrating).then(|| self.sidebar_toggle(cx)))
    }

    fn show(&mut self, screen: Screen, window: &mut Window, cx: &mut Context<'_, Self>) {
        if let Some(row) = SCREENS.iter().find(|row| row.screen == screen) {
            self.show_screen(row, window, cx);
        }
    }

    fn list_column(&self, width: f32, window: &Window, cx: &Context<'_, Self>) -> Div {
        div()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .border_r_1()
            .border_color(rgb(self.theme.color(Token::Line).hex()))
            .children(self.list_status())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.workspace_list(window, cx)),
            )
            .children(self.prompt_line())
            .children(self.list_note())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .child(self.sidebar_toggle(cx)),
            )
    }

    fn prompt_line(&self) -> Option<Div> {
        self.controller.prompt().map(|line| {
            div()
                .px(px(PAD))
                .text_color(rgb(self.theme.color(Token::InkBright).hex()))
                .child(format!("New workspace <repo> <id>: {line}_"))
        })
    }

    /// Lineage, steps and tickets under the context header; none when folded.
    fn panel_body(
        &self,
        prepared: Option<&(TopView, Option<String>, ScrollHandle)>,
        cx: &Context<'_, Self>,
    ) -> Option<AnyElement> {
        let (view, note, scroll) = prepared.filter(|_| self.context.fold == Fold::Open)?;
        let steps = self.header().card.and_then(|card| card.steps);
        let ci = self
            .panel_card()
            .and_then(|card| CiMark::of_claims(&card.claims));
        let clicked = cx.weak_entity();
        let on_click: top_view::OnClick = Rc::new(move |click, window, cx| {
            clicked
                .update(cx, |shell, cx| shell.click_top(click, window, cx))
                .unwrap_or_default();
        });
        let around = top_view::Around {
            steps: steps.as_ref(),
            ci,
            note: note.as_deref(),
            filter: &self.context.filter,
            down: self.link.down(),
            on_click: &on_click,
        };

        Some(top_view::top(view, around, scroll, &self.theme).into_any_element())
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
            hold_banner::banner(hold, status_bar::epoch_ms(), &link, thaw, &self.theme)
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
        let orchestrating = self.overlay == Overlay::Tab(Tab::Orchestrator);
        let header = self.header_bar(cx);
        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            f32::from(viewport.height),
            self.section.list_width,
            self.section.top_height,
            self.controller.column_shown(),
        );
        let sizes = self.fit_top(sizes);
        let width = f32::from(viewport.width);
        let left = self.left_fit(sizes, width);
        let room = self.left_room(sizes, width);
        let bottom = self.bottom_fit(sizes, f32::from(viewport.height));
        let keyboard = self.focus.is_focused(window) && !self.top_focused && !self.turns_focused();
        let pane = self.pane_area(window, sizes, keyboard, cx);
        let right = self.right_fit(sizes, width);
        self.drawers.unseen = self.overlay.is_panel() && right == Fit::Hidden;
        if [left, bottom, right].contains(&Fit::Over) {
            self.terminals.show(Vec::new());
        }
        let prepared = self.top.as_mut().map(TopState::prepare);
        let turns = self.turns_element(left, cx);
        let (strip, column) = match left {
            Fit::Beside(_) | Fit::Over => (None, turns),
            Fit::Hidden => (turns, None),
        };
        let top = self.panel_body(prepared.as_ref(), cx);
        let (top, pane) = match bottom {
            Fit::Beside(height) => (
                top.map(|element| top_row(&self.theme, height, element, self.top_focused)),
                pane,
            ),
            Fit::Over => (None, top),
            Fit::Hidden => (None, pane),
        };
        let (column, pane) = match left {
            Fit::Over => (None, column),
            Fit::Beside(_) | Fit::Hidden => (column, pane),
        };
        let main = div()
            .id("bottom-drawer")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .on_drag_move(cx.listener(Self::drag_bottom))
            .children(header)
            .children(orchestrating.then(|| self.list_status()).flatten())
            .children(strip)
            .children((!orchestrating).then(|| self.hold_banner(cx)).flatten())
            .children(pane.map(|pane| div().flex_1().min_h_0().w_full().child(pane)))
            .children(top)
            .children(orchestrating.then(|| self.prompt_line()).flatten())
            .children(
                (orchestrating || self.controller.column_shown() == Column::Gone)
                    .then(|| self.list_note())
                    .flatten(),
            )
            .children(match bottom {
                Fit::Beside(height) => Some(self.bottom_handle(height, cx)),
                Fit::Over | Fit::Hidden => None,
            });
        let beside = div()
            .id("left-drawer")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .on_drag_move(
                cx.listener(move |shell, moved: &DragMoveEvent<LeftDrag>, _, cx| {
                    shell.drag_left(moved, room, cx);
                }),
            )
            .children(column)
            .child(main)
            .children(match left {
                Fit::Beside(width) => Some(self.left_handle(width, cx)),
                Fit::Over | Fit::Hidden => None,
            });
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .children(match self.controller.column_shown() {
                Column::Gone => None,
                column if orchestrating || column == Column::Rail => {
                    Some(self.rail_column(orchestrating, cx))
                }
                Column::List | Column::Rail => Some(self.list_column(sizes.sidebar, window, cx)),
            })
            .child(beside)
    }

    fn drag_bottom(
        &mut self,
        moved: &DragMoveEvent<BottomDrag>,
        _: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let height = f32::from(moved.bounds.bottom()) - f32::from(moved.event.position.y);
        let area = f32::from(moved.bounds.size.height)
            - f32::from(pr_header::height(&self.header()))
            - summary_height()
            - self.banner_height();
        self.drawers.bottom = self.drawers.bottom.dragged(
            height,
            size::BOTTOM_DRAWER_MIN,
            area,
            size::PANE_HEADER + size::MIN_TERMINAL,
        );
        self.drawers.drag = Drag::Held;
        cx.notify();
    }

    fn drag_left(
        &mut self,
        moved: &DragMoveEvent<LeftDrag>,
        (taken, keep): (f32, u16),
        cx: &mut Context<'_, Self>,
    ) {
        let width = f32::from(moved.event.position.x) - f32::from(moved.bounds.left());
        self.drawers.left = self.drawers.left.dragged(
            width,
            size::LEFT_DRAWER_MIN,
            f32::from(moved.bounds.size.width) - taken,
            keep,
        );
        self.drawers.drag = Drag::Held;
        cx.notify();
    }

    /// The turns: the whole drawer when open, else its summary row.
    fn turns_element(&mut self, fitted: Fit, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let edge = edge_of(self.turns_focused());
        let open = fitted != Fit::Hidden;
        let top = self.top.as_mut()?;
        let summary = top.turns.summary(open);
        let rows = open.then(|| top.turns.lines());
        top.follow_turn(
            rows.as_ref()
                .and_then(|rows| rows.iter().position(|row| row.selected)),
        );
        let parts = DrawerParts {
            summary,
            rows,
            scroll: top.turns_scroll.clone(),
        };
        let shell = cx.entity().downgrade();
        let theme = &self.theme;
        let cursor = parts
            .rows
            .as_deref()
            .and_then(|rows| rows.iter().position(|row| row.selected));
        let row = move |index: usize, line: Div| {
            let line = line.clickable_unless(cursor == Some(index), theme);
            turn_row(shell.clone(), index, line)
        };
        let summary_hover = paint(theme, Some(Token::Hull)).opacity(SUMMARY_HOVER_OPACITY);
        let drawer = turns_drawer(&self.theme, &parts, edge, &row).child(
            div()
                .id("turns-summary")
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(summary_height()))
                .cursor_pointer()
                // It lies over the summary's text, so its fill lets that show through.
                .hover(move |style| style.bg(summary_hover))
                .on_click(cx.listener(|this, _, window, cx| this.toggle_turns(window, cx))),
        );

        Some(match fitted {
            Fit::Beside(width) => drawer.w(px(width)).h_full().flex_none().into_any_element(),
            Fit::Over => drawer.size_full().into_any_element(),
            Fit::Hidden => drawer.w_full().flex_none().into_any_element(),
        })
    }

    /// Drawn panes hand over their failures as they are built, so this comes after them.
    fn log_standing_failures(&mut self) {
        if let ListState::Failed(message) = &self.list_state {
            lines_view::fault(message);
        }
        if let Some(message) = lines_view::older_notice() {
            lines_view::fault(message);
        }
        for (workspace, message) in self.diff_error.iter().chain(&self.switch_error) {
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
        self.errors
            .stand(status_bar::epoch_ms(), &lines_view::take_faults());
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        self.prepare_frame(window, cx);
        let listed = self.controller.workspaces().cards();
        self.removals
            .leaving
            .retain(|ws, before| still_leaving(listed, ws, before));
        let main = panel_host::panel_over_body(self, cx)
            .or_else(|| self.full_diff_area(window, cx))
            .unwrap_or_else(|| self.body(window, cx).into_any_element());
        self.log_standing_failures();
        div()
            .size_full()
            .typeset(text::LABEL)
            .font_features(FontFeatures::disable_ligatures())
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(kit::CONTEXT)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // An open prompt takes every key, so no chord can carry the keyboard away from it.
                if this.controller.prompt().is_some() {
                    return;
                }
                this.leave_full_diff(event);
                if this.close_needed_on_escape(event)
                    || this.on_log_escape(event)
                    || this.on_palette_key(event, window, cx)
                    || this.on_shortcuts(event, window, cx)
                    || this.on_leader(event, window, cx)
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
            .bg(rgb(self.theme.color(Token::Deck).hex()))
            .text_color(rgb(self.theme.color(Token::Ink).hex()))
            .child(self.title_bar(cx))
            .children(self.disconnected_banner(cx))
            .child(main)
            .child(self.status_bar(cx))
            .children(self.needed_layer(cx))
            .children(self.gallery_layer())
            .children(self.shortcuts_layer(cx))
            .into_any_element()
    }
}

#[derive(Default)]
struct PaneScrolls {
    reviews: ScrollHandle,
    checks: UniformListScrollHandle,
    finished: ScrollHandle,
}

#[derive(Debug, PartialEq, Eq)]
enum Reply {
    Posted(Tab),
    Review(String),
    Bound,
    Started { repo: String, id: String },
}

impl Reply {
    fn of(tab: Tab, call: &ActionCall) -> Self {
        let word = |name: &str| call.args.get(name).and_then(|value| value.as_str());
        match (call.action, word("repo"), word("id")) {
            (Action::BindingRun, ..) => Self::Bound,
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

#[derive(Default)]
struct MoreMenu {
    open: Option<(String, Dropped)>,
    was_open: bool,
    stale: bool,
    /// The split's content picker.
    sides: split_view::SideMenu,
}

#[derive(Default)]
struct PickerMenu {
    open: Option<(String, FocusHandle)>,
    was_open: bool,
}

fn open_editor(menu: TopMenu) -> Result<(), String> {
    let mut argv = menu.editor.ok_or("no editor set")?.argv;
    argv.push(menu.dir.clone());

    launch::detached(&argv, &menu.dir)
}

fn open_terminal(dir: &str) -> Result<(), String> {
    let named = std::env::var("TERMINAL").ok();

    launch::detached(&launch::terminal(named.as_deref()), dir)
}

fn more_entry(ws: &str, row: MoreRow, shell: &WeakEntity<Shell>) -> Vec<Entry> {
    let (ws, shell, what) = (ws.to_owned(), shell.clone(), row.what);
    let mut item = Item::new(row.label);
    let separated = matches!(what, More::Restart | More::CleanUp);
    if what == More::CleanUp {
        item = item.destructive();
    }
    if let Some(reason) = row.reason {
        item = item.disabled(reason);
    }
    let item = item.on_click(move |window, cx| {
        let _gone = shell.update(cx, |shell, cx| {
            shell.more_from_menu(&ws, &what, window, cx);
        });
    });

    separated
        .then_some(Entry::Separator)
        .into_iter()
        .chain([Entry::Item(item)])
        .chain(row.note.map(|note| Entry::Header(note.into())))
        .collect()
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// The new-workspace prompt.
    Popup,
    /// On a review chunk.
    Note,
    /// Asked of a proposal.
    Change,
    Denial,
    /// With the top pane focused.
    Filter,
    Comment,
}

/// A note left open in an overlay that is not showing does not count.
fn is_typing(overlay: Overlay, open: &[Field]) -> bool {
    overlay == Overlay::Composer
        || open.iter().any(|field| match field {
            Field::Popup | Field::Filter | Field::Comment => true,
            Field::Note => overlay == Overlay::Review,
            Field::Change => overlay == Overlay::Proposals,
            Field::Denial => matches!(overlay, Overlay::Requests | Overlay::Tab(Tab::Requests)),
        })
}

const BOARDS_READ_LIMIT: Duration = Duration::from_secs(60);

fn refresh_path(scope: Option<WorklistScope>, force: bool) -> String {
    let query: Vec<String> = force
        .then(|| "force=1".to_owned())
        .into_iter()
        .chain(scope.map(|scope| format!("scope={}", scope.as_str())))
        .collect();

    format!("/refresh/worklist?{}", query.join("&"))
}

fn post_refresh(
    daemon: Option<&Daemon>,
    scope: Option<WorklistScope>,
    force: bool,
) -> Result<(), String> {
    let daemon = daemon.ok_or_else(|| DOWN.to_owned())?;

    daemon
        .within(BOARDS_READ_LIMIT)
        .post(&refresh_path(scope, force))
        .map_err(|error| format!("Refresh: {error}"))
}

pub(crate) fn key_of(keystroke: &gpui::Keystroke) -> Key {
    let modifiers = [
        (keystroke.modifiers.control, Modifiers::CTRL),
        (keystroke.modifiers.shift, Modifiers::SHIFT),
        (keystroke.modifiers.alt, Modifiers::ALT),
    ]
    .into_iter()
    .filter(|(held, _)| *held)
    .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier));

    Key {
        name: keystroke.key.clone(),
        modifiers,
    }
}

/// I the chat composer, L work waiting for local review, P proposals, R requests waiting on the user.
fn overlay_chord(event: &KeyDownEvent) -> Option<Overlay> {
    if is_toggle_composer(event) {
        Some(Overlay::Composer)
    } else if is_toggle_review(event) {
        Some(Overlay::Review)
    } else if is_toggle_proposals(event) {
        Some(Overlay::Proposals)
    } else if is_toggle_requests(event) {
        Some(Overlay::Requests)
    } else {
        None
    }
}

const fn edge_of(focused: bool) -> Token {
    if focused { Token::Focus } else { Token::Line }
}

fn top_row(theme: &Theme, height: f32, top: AnyElement, focused: bool) -> Div {
    div()
        .h(px(height))
        .flex_none()
        .flex()
        .overflow_hidden()
        .border_t_1()
        .border_color(rgb(theme.color(edge_of(focused)).hex()))
        .child(div().flex_1().h_full().overflow_hidden().child(top))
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
                    shell.pick_armada(name, window, cx);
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
                if shell.controller.hover(ws, over) {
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
        listed: Rc::new(move |repo, number| listed.contains(&(repo.to_owned(), number))),
    }
}

const SUMMARY_HOVER_OPACITY: f32 = 0.6;

fn turn_row(shell: WeakEntity<Shell>, index: usize, line: Div) -> AnyElement {
    line.id(("turn-row", index))
        .on_click(move |_, window, cx| {
            shell
                .update(cx, |shell, cx| shell.click_turns(index, window, cx))
                .unwrap_or_default();
        })
        .into_any_element()
}

struct DrawerParts {
    summary: ViewLine,
    rows: Option<Vec<ViewLine>>,
    scroll: ScrollHandle,
}

fn turns_drawer(
    theme: &Theme,
    parts: &DrawerParts,
    edge: Token,
    row: &dyn Fn(usize, Div) -> AnyElement,
) -> Div {
    let frame = div()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .border_color(rgb(theme.color(edge).hex()));
    let frame = match parts.rows {
        Some(_) => frame.border_r_1(),
        None => frame.border_b_1(),
    };

    frame
        .child(lines_view::grid(
            std::slice::from_ref(&parts.summary),
            theme,
            &|_, line| line.into_any_element(),
        ))
        .children(parts.rows.as_deref().map(|rows| {
            div().flex_1().min_h_0().flex().flex_col().child(
                lines_view::grid(rows, theme, row)
                    .h_full()
                    .id("turns-rows")
                    .overflow_y_scroll()
                    .track_scroll(&parts.scroll),
            )
        }))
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
        if std::mem::take(&mut self.more.stale) {
            self.more.open = None;
            cx.defer_in(window, Self::open_more);
        }
        if self
            .replaced
            .take()
            .is_some_and(|old| old.is_focused(window))
        {
            cx.defer_in(window, Self::focus_tab);
        }
        self.watch_needed(cx);
        let element = self.build(window, cx);
        self.stats.record(begun.elapsed());

        element
    }
}

fn level_field(
    field: &LevelField,
    mapping: &LevelMapping,
    window: &mut Window,
    cx: &mut Context<'_, Shell>,
) -> Entity<InputState> {
    let text = field.text(mapping);

    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(field.built_in)
            .default_value(text)
    })
}

fn views_section(settings: &Settings) -> GuiViewsSection {
    settings
        .sock
        .as_ref()
        .map_or_else(GuiViewsSection::default, |sock| worker::load_section(sock))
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

fn note_line(shell: &WeakEntity<Shell>, shown: usize, cx: &mut App) {
    shell
        .update(cx, |shell, cx| {
            shell.proposals.note_at(shown);
            cx.notify();
        })
        .unwrap_or_default();
}

fn proposal_presses(shell: WeakEntity<Shell>) -> requests_view::OnPress {
    Rc::new(move |name, window, cx| {
        shell
            .update(cx, |shell, cx| shell.press_proposal(name, window, cx))
            .unwrap_or_default();
    })
}

#[cfg(test)]
mod tests {
    use gpui::{MouseButton, MouseUpEvent, TestAppContext, VisualTestContext};
    use ob_gui_api::Workspaces;
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_removal_is_leaving_until_its_card_goes_or_shows_a_new_error() {
        let mut card = work_card();
        let ws = card.ws.clone();
        let mut before = Some("old".to_owned());
        let mut leaving = |error: Option<&str>| {
            card.face.remove_error = error.map(str::to_owned);
            still_leaving(std::slice::from_ref(&card), &ws, &mut before)
        };

        assert_eq!(
            [Some("old"), None, Some("old")].map(&mut leaving),
            [true, true, false]
        );
        assert!(!still_leaving(&[], &ws, &mut None));
    }

    #[test]
    fn a_start_answer_goes_back_to_the_ticket_it_was_for() {
        let reply = Reply::of(Tab::Work, &start_call("app", "7"));

        assert_eq!(
            reply,
            Reply::Started {
                repo: "app".to_owned(),
                id: "7".to_owned()
            }
        );
    }

    #[test]
    fn a_refresh_posts_a_forced_worklist_read_and_is_refused_with_no_server() {
        use std::io::{BufRead as _, BufReader, Write as _};

        let dir = PathBuf::from("/tmp").join(format!("obg-refresh-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let sock = dir.join("obd.sock");
        let listener = std::os::unix::net::UnixListener::bind(&sock).expect("binds");
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accepts");
            let head: Vec<String> = BufReader::new(&stream)
                .lines()
                .map(|line| line.expect("reads"))
                .take_while(|line| !line.is_empty())
                .collect();
            stream
                .write_all(b"HTTP/1.0 202 Accepted\r\n\r\n")
                .expect("writes");
            head
        });
        let daemon = Daemon::new(sock, Duration::from_secs(2));

        assert_eq!(post_refresh(Some(&daemon), None, true), Ok(()));
        assert_eq!(
            server.join().expect("server").first().map(String::as_str),
            Some("POST /refresh/worklist?force=1 HTTP/1.0")
        );
        assert_eq!(post_refresh(None, None, true), Err(DOWN.to_owned()));
        std::fs::remove_dir_all(&dir).expect("removes");
    }

    fn newest_error(shell: &Shell) -> Option<String> {
        shell
            .errors
            .newest()
            .next()
            .map(|fault| fault.message.clone())
    }

    #[gpui::test]
    fn ctrl_k_opens_the_palette_and_enter_runs_the_entry(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();

        cx.simulate_keystrokes("ctrl-k");
        cx.run_until_parked();
        assert!(shell.read_with(cx, |shell, _| shell.palette.is_some()));

        cx.simulate_input("keyboard shortcuts");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();

        assert_eq!(
            shell.read_with(cx, |shell, _| shell.cover),
            Cover::Shortcuts
        );

        // Over the shortcuts sheet.
        cx.simulate_keystrokes("ctrl-k");
        cx.run_until_parked();
        cx.simulate_input("new");
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        cx.simulate_input("ab");
        cx.simulate_keystrokes("alt-s ctrl-k");
        cx.simulate_input("c");

        assert_eq!(
            shell.read_with(cx, |shell, _| (
                shell.cover,
                shell.controller.prompt().map(str::to_owned)
            )),
            (Cover::None, Some("abc".to_owned()))
        );
    }

    const DIFF_REPLY: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-two\n+three\n"}]}"#;

    fn work_shell(
        cx: &mut TestAppContext,
        sock: Option<PathBuf>,
    ) -> (Entity<Shell>, &mut VisualTestContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock },
                stub: None,
                theme_changes: None,
            };
            let mut controller =
                Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            controller.open_workspace("work");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        cx.run_until_parked();
        (made.expect("a shell"), cx)
    }

    fn work_card() -> Card {
        Card {
            ws: "work".to_owned(),
            activity: Activity::from_name("idle"),
            claims: Vec::new(),
            iceboxed: false,
            blocked: false,
            review: false,
            group: None,
            waiting_since: None,
            face: ob_gui_api::Face::default(),
            block: None,
            tasks: None,
            since: None,
            background: false,
        }
    }

    #[gpui::test]
    fn the_filter_key_types_into_the_field_and_alt_t_unfolds_the_panel(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let mut controller =
                Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            controller.open_workspace("work");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();
        let mut after = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            cx.update(|window, cx| {
                let shell = shell.read(cx);
                (
                    shell.context.filter.focus_handle(cx).is_focused(window),
                    shell.context.filter.read(cx).value().to_string(),
                    shell.top.as_ref().map(|top| top.host.filter().to_owned()),
                )
            })
        };
        let typed = |focused, text: &str| (focused, text.to_owned(), Some(text.to_owned()));

        assert_eq!(after("alt-t /"), typed(true, ""));
        assert_eq!(after("a b"), typed(true, "ab"));
        assert_eq!(after("escape"), typed(false, "ab"));
        assert_eq!(
            after("escape"),
            typed(false, "ab"),
            "first closes the diff panel"
        );
        assert_eq!(after("escape"), typed(false, ""));

        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.click_top(Click::Sort(ob_gui_views::Sort::Priority), window, cx);
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| shell.read(cx).focus.is_focused(window)));

        cx.simulate_keystrokes("/");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.header_press(Press::Collapse, window, cx);
            });
        });
        cx.run_until_parked();
        assert!(cx.update(|window, cx| {
            let shell = shell.read(cx);
            shell.context.fold == Fold::Folded
                && !shell.top_focused
                && !shell.context.filter.focus_handle(cx).is_focused(window)
        }));
        cx.simulate_keystrokes("alt-t");
        assert!(shell.read_with(cx, |shell, _| {
            shell.context.fold == Fold::Open && shell.top_focused
        }));
    }

    #[gpui::test]
    fn escape_closes_only_the_diff_panel_and_a_followed_diff_holds_under_it(
        cx: &mut TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("obg-panel-{}", std::process::id()));
        let (_, posted) =
            crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, DIFF_REPLY);
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings {
                    sock: Some(dir.join("obd.sock")),
                },
                stub: None,
                theme_changes: None,
            };
            let mut controller =
                Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            controller.open_workspace("work");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();
        cx.simulate_keystrokes("alt-d shift-d f");
        cx.run_until_parked();

        let held = shell.update(cx, |shell, cx| {
            panel_host::read_panel(shell, "work", r#"{"seq":1,"open":true,"title":"t"}"#, cx);
            panel_host::read_panel(shell, "work", r#"{"seq":2,"open":true,"title":"u"}"#, cx);
            cx.notify();
            shell.follow_loaded("work", Err("gone".to_owned()), cx);
            (
                shell.over.peek.state.open("work").is_some(),
                shell.diff_error.is_some(),
                shell.over.peek.ticking.is_some(),
            )
        });
        cx.run_until_parked();
        let body = cx.debug_bounds("diff-panel").expect("the panel is drawn");
        cx.simulate_event(gpui::ScrollEvent {
            position: body.center(),
            delta: gpui::ScrollDelta::Lines(gpui::point(0.0, -3.0)),
            ..gpui::ScrollEvent::default()
        });
        let scrolled = shell.update(cx, |shell, _| {
            shell.over.peek.state.due_touch(Instant::now())
        });
        assert_eq!(scrolled, Some(("work".to_owned(), 2)));
        shell.update(cx, |shell, _| {
            if let Some(daemon) = &shell.daemon {
                daemon.set_down(false);
            }
        });
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let after = shell.update(cx, |shell, cx| {
            let open = shell.over.peek.state.open("work").is_some();
            let full = shell.full_diff().is_some();
            shell.follow_loaded("work", Err("gone".to_owned()), cx);
            (open, full, shell.diff_error.is_some())
        });
        let closes = posted
            .lock()
            .expect("lock")
            .iter()
            .filter(|body| body["action"] == "diff-panel-close")
            .count();

        let _removed = std::fs::remove_dir_all(&dir);
        assert_eq!(
            (held, after, closes),
            ((true, false, true), (false, true, true), 1)
        );
    }

    #[gpui::test]
    fn an_opening_diff_is_read_off_the_ui_thread_and_a_failed_read_is_undone(
        cx: &mut TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("obg-open-{}", std::process::id()));
        let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
        let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));
        let files = |shell: &mut Shell| {
            shell
                .diffs
                .get("work")
                .map(|pane| pane.state().files().len())
        };
        let open = |cx: &mut VisualTestContext| {
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.diff_column.split.shows = Shows::Left;
                    shell.open_full_diff(window, cx);
                    // A new pane stays empty until the read lands.
                    (shell.full_diff().is_some(), files(shell))
                })
            })
        };

        shell.update(cx, |shell, _| shell.diffs.retain(|_| false));
        let asked = open(cx);
        cx.run_until_parked();
        let read = shell.update(cx, |shell, _| files(shell));
        assert_eq!((asked, read), ((true, Some(0)), Some(1)));

        shell.update(cx, |shell, _| {
            shell.over.full = None;
            shell.diffs = Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
        });
        let before = cx.update(|window, cx| window.focused(cx));
        open(cx);
        cx.run_until_parked();
        let after = cx.update(|window, cx| window.focused(cx));
        let covered = shell.update(cx, |shell, _| shell.full_diff().is_some());
        let said = shell.update(cx, |shell, _| {
            shell
                .errors
                .newest()
                .any(|fault| fault.message == "work: No server: cannot load the diff")
        });
        let _removed = std::fs::remove_dir_all(&dir);
        assert_eq!((covered, after == before), (false, true));
        assert!(said);
    }

    #[gpui::test]
    fn a_failed_read_after_a_toggle_or_an_editor_leaves_the_error_on_the_diff(
        cx: &mut TestAppContext,
    ) {
        let (shell, cx) = work_shell(cx, None);
        let failed = |cx: &mut VisualTestContext, from: Opening| {
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| {
                    shell.diffs = Diffs::new(PathBuf::from("/nonexistent"), Theme::darcula(), None);
                    shell.diff_error = None;
                    match from {
                        Opening::Editor => shell.reopen_diff("work", window, cx),
                        Opening::Toggle | Opening::Cover => {
                            shell.start_open("work".to_owned(), from, cx);
                        }
                    }
                });
            });
            cx.run_until_parked();
            shell.update(cx, |shell, _| {
                shell.diff_error.take().map(|(_, message)| message)
            })
        };

        let said = [Opening::Toggle, Opening::Editor].map(|from| failed(cx, from));

        let expected = Some("No server: cannot load the diff".to_owned());
        assert_eq!(said, [expected.clone(), expected]);
    }

    #[gpui::test]
    fn a_turn_follow_or_a_reopen_leaves_the_read_in_flight_its_job(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("obg-pending-{}", std::process::id()));
        let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
        let (shell, cx) = work_shell(cx, Some(dir.join("obd.sock")));

        cx.update(|_, cx| {
            shell.update(cx, |shell, cx| {
                shell.diffs.retain(|_| false);
                shell.start_open("work".to_owned(), Opening::Toggle, cx);
                shell.follow_turn_diff("work", 1, None, cx);
            });
        });
        cx.run_until_parked();
        let followed = shell.update(cx, |shell, _| {
            shell
                .diffs
                .get("work")
                .map(|pane| pane.state().files().len())
        });
        cx.update(|_, cx| {
            shell.update(cx, |shell, cx| {
                shell.switch_scope("work", Scope::Uncommitted, cx);
                shell.start_open("work".to_owned(), Opening::Toggle, cx);
            });
        });
        cx.run_until_parked();
        let reopened = shell.update(cx, |shell, _| shell.diffs.scope("work"));

        let _removed = std::fs::remove_dir_all(&dir);
        assert_eq!((followed, reopened), (Some(1), Scope::Uncommitted));
    }

    #[gpui::test]
    fn the_full_diff_closes_back_to_where_it_was_opened(cx: &mut TestAppContext) {
        let dir = std::env::temp_dir().join(format!("obg-full-{}", std::process::id()));
        let (_, _posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF_REPLY);
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings {
                    sock: Some(dir.join("obd.sock")),
                },
                stub: None,
                theme_changes: None,
            };
            let mut controller =
                Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            controller.open_workspace("work");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();
        let headed = shell.update(cx, |shell, _| {
            let agent = shell.shows_agent("work");
            shell.toggle_shell();
            let terminal = shell.shows_agent("work");
            shell.toggle_shell();
            (agent, terminal)
        });
        assert_eq!(headed, (true, false));
        let mut after = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            shell.update(cx, |shell, _| {
                (
                    shell.full_diff().is_some(),
                    shell.placement("work") != Placement::Hidden,
                    shell.diffs.get("work").map(|pane| pane.scope()),
                )
            })
        };

        let seen = [
            after("alt-d"),
            after("shift-d"),
            after("t"),
            after("q"),
            after("alt-shift-d"),
            after("escape"),
            after("alt-d"),
            after("alt-shift-d"),
            after("shift-d"),
        ];

        let followed = shell.update(cx, |shell, cx| {
            shell.over.full = Some("work".to_owned());
            shell.follow_loaded("work", Err("gone".to_owned()), cx);
            shell.diff_error.take().map(|(_, message)| message)
        });
        let left = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.over.full = Some("work".to_owned());
                shell.go_to("work", window, cx);
                let by_notice = shell.full_diff().is_none();
                shell.over.full = Some("work".to_owned());
                shell.replay("alt-d", window, cx);
                (by_notice, shell.full_diff().is_none())
            })
        });

        let _removed = std::fs::remove_dir_all(&dir);
        assert_eq!((followed, left), (Some("gone".to_owned()), (true, true)));
        let branch = Some(Scope::Branch);
        let uncommitted = Some(Scope::Uncommitted);
        assert_eq!(
            seen,
            [
                (false, true, branch),
                (true, true, branch),
                (true, true, uncommitted),
                (false, true, uncommitted),
                (true, true, uncommitted),
                (false, true, uncommitted),
                (false, false, uncommitted),
                (true, false, uncommitted),
                (false, false, uncommitted),
            ]
        );
    }

    #[gpui::test]
    fn the_orchestrator_screen_asks_obd_for_the_session_and_a_workspace_leaves_it(
        cx: &mut TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("obg-orch-{}", std::process::id()));
        let (_, _posted) = crate::test_obd::fake_obd(&dir, r#"{"error":"none"}"#, "{}");
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings {
                    sock: Some(dir.join("obd.sock")),
                },
                stub: None,
                theme_changes: None,
            };
            let mut controller =
                Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            controller.open_workspace("work");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.run_until_parked();
        let mut after = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            shell.update(cx, |shell, _| {
                let asked = shell
                    .terminals
                    .take_failure(&Terminals::orchestrator_id())
                    .is_some_and(|message| message.contains("agent reply"));
                (shell.open_tab(), asked)
            })
        };

        let seen = [after("f1"), after("f2"), after("f1"), after("alt-1")];

        let _removed = std::fs::remove_dir_all(&dir);
        let asked_obd = (Some(Tab::Orchestrator), true);
        assert_eq!(seen, [asked_obd, (None, false), asked_obd, (None, false)]);
    }

    #[gpui::test]
    fn the_orchestrator_pane_reaches_the_right_edge_of_the_window(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(vec![work_card()]), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            gpui_component::Root::new(shell, window, cx)
        });
        cx.simulate_keystrokes("f1");
        cx.run_until_parked();

        let pane = cx.debug_bounds("orchestrator-pane").expect("the pane");
        let window_width = cx.update(|window, _| window.viewport_size().width);
        assert_eq!(pane.right(), window_width);
    }

    #[gpui::test]
    fn a_thread_resolved_by_mouse_asks_first(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        let target = ob_gui_views::ReviewTarget {
            repo: "acme/api".to_owned(),
            number: 1,
            order: Some(1),
            ci: None,
            updated: String::new(),
            since: None,
        };
        let diff = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-a\n+b\n";
        let view = serde_json::json!({ "repos": [{ "repo": "acme/api", "diff": diff }] });
        let said = include_str!("../../../proto/fixtures/gui/gui-pr-threads.full.json")
            .replace("src/app.ts", "a.rs")
            .replace("\"line\": 12", "\"line\": 1")
            .replace("\"resolved\": true", "\"resolved\": false");

        shell.update_in(cx, |shell, window, cx| {
            let job = shell
                .review_diff
                .want(vec![target.clone()])
                .expect("a read");
            let read = (
                target,
                serde_json::from_value(view).map_err(|error| error.to_string()),
                Ok(serde_json::from_str(&said).expect("fixture")),
            );
            let loaded = ReadDiffs {
                ticket: job.ticket,
                reads: vec![read],
            };
            assert!(shell.review_diff.install(loaded, Theme::darcula()));
            let press = |name: &str, modifiers| Key {
                name: name.to_owned(),
                modifiers,
            };
            shell.review_diff.key(&press("d", Modifiers::SHIFT));
            for _ in 0..20 {
                if shell
                    .review_diff
                    .pane()
                    .is_some_and(|pane| pane.state().on_thread())
                {
                    break;
                }
                shell.review_diff.key(&press("j", Modifiers::NONE));
            }
            assert!(
                shell
                    .review_diff
                    .pane()
                    .is_some_and(|pane| pane.state().on_thread())
            );
            shell.pick_in_review_diff(
                Pick::Command(ob_gui_diff_gpui::Command::ResolveThread),
                window,
                cx,
            );
        });
        cx.run_until_parked();

        assert!(cx.update(Window::has_active_dialog));
    }

    fn bare_shell(cx: &mut TestAppContext) -> (Entity<Shell>, &mut VisualTestContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        // A shown workspace attaches its terminal, which must never reach this machine's sessions.
        shell.update(cx, |shell, _| {
            shell.terminals = Terminals::new(PathBuf::from("/dev/null/obg"), Theme::darcula());
            shell.diff_column.split = Split::default();
            shell.root = PathBuf::from("/dev/null/obg");
        });
        (shell, cx)
    }

    #[gpui::test]
    fn the_turns_drawer_stays_open_across_a_screen_without_panels(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
            shell.controller.apply_sidebar(one).expect("reads");
            shell.controller.open_workspace("work");
            cx.notify();
        });
        cx.run_until_parked();
        cx.update(|window, cx| shell.update(cx, |shell, cx| shell.toggle_turns(window, cx)));

        for screen in [Screen::Work, Screen::Fleet] {
            let row = SCREENS
                .iter()
                .find(|row| row.screen == screen)
                .expect("a row");
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| shell.show_screen(row, window, cx));
            });
            cx.run_until_parked();
        }

        let open = shell.read_with(cx, |shell, _| {
            shell.top.as_ref().map(|top| top.drawer != Drawer::Shut)
        });
        assert_eq!(open, Some(true));
    }

    #[gpui::test]
    fn a_left_click_on_a_card_opens_its_workspace_and_a_right_click_does_not(
        cx: &mut TestAppContext,
    ) {
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            let one = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false}]}"#;
            shell.controller.apply_sidebar(one).expect("reads");
            cx.notify();
        });
        cx.run_until_parked();
        let focused = |shell: &Shell| shell.controller.workspaces().focused().map(str::to_owned);

        let full = cx.debug_bounds("card-work").expect("a card");
        cx.simulate_mouse_down(
            full.center(),
            MouseButton::Right,
            gpui::Modifiers::default(),
        );
        cx.simulate_mouse_up(
            full.center(),
            MouseButton::Right,
            gpui::Modifiers::default(),
        );
        cx.run_until_parked();
        let after_right = shell.read_with(cx, |shell, _| focused(shell));
        cx.simulate_keystrokes("escape");

        // Work lists nothing, so the other screen a card is clicked from is Reviews.
        shell.update(cx, |shell, cx| {
            let review = r#"{"workspaces":[{"ws":"work","agent":{"state":"idle"},"repos":[],"iceboxed":false,"blocked":false,"review":true}]}"#;
            shell.controller.apply_sidebar(review).expect("reads");
            cx.notify();
        });
        let seen: Vec<_> = [false, true]
            .into_iter()
            .map(|compact| {
                if compact {
                    shell.update(cx, |shell, cx| {
                        shell.controller.close_tab();
                        cx.notify();
                    });
                    cx.update(|window, cx| {
                        shell.update(cx, |shell, cx| shell.replay("v", window, cx));
                    });
                }
                shell.update(cx, |shell, cx| {
                    shell.overlay = Overlay::Tab(Tab::Prs);
                    cx.notify();
                });
                cx.run_until_parked();
                // The Reviews screen starts with the sidebar collapsed.
                shell.update(cx, |shell, cx| {
                    shell.controller.toggle_sidebar();
                    cx.notify();
                });
                cx.run_until_parked();
                let card = cx.debug_bounds("card-work").expect("a card");
                cx.simulate_click(card.center(), gpui::Modifiers::default());
                cx.run_until_parked();
                shell.read_with(cx, |shell, _| {
                    (focused(shell), shell.open_tab(), shell.controller.compact())
                })
            })
            .collect();

        let work = Some("work".to_owned());
        assert_eq!(after_right, None);
        assert_eq!(seen, [(work.clone(), None, false), (work, None, true)]);
    }

    #[gpui::test]
    fn an_arrival_flashes_the_bell_until_its_timer_runs_out(cx: &mut TestAppContext) {
        use crate::controls::button::Bell::{Flash, Lit, Quiet};
        let (shell, cx) = bare_shell(cx);
        let look = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| shell.needed.bell.look())
        };
        let before = look(cx);

        shell.update(cx, |shell, cx| {
            let waiting = listed(&[("asks", "waiting-for-input")]);
            shell.take_sidebar(&waiting, cx).expect("reads");
        });
        let arrived = look(cx);
        let ticks = [(); 4].map(|()| {
            cx.executor().advance_clock(Duration::from_millis(200));
            look(cx)
        });

        assert_eq!((before, arrived), (Quiet, Flash));
        assert_eq!(ticks, [Lit, Flash, Lit, Lit]);
    }

    #[gpui::test]
    fn alt_space_opens_what_needs_you_first_and_again_the_next(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        let fixture = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let mut sidebar: serde_json::Value = serde_json::from_str(fixture).expect("the fixture");
        let first = sidebar["workspaces"][0].clone();
        let row = |ws: &str, since: u64| {
            let mut row = first.clone();
            row["ws"] = ws.into();
            row["group"] = "waiting-for-input".into();
            row["waitingSince"] = since.into();
            row
        };
        sidebar["workspaces"] = vec![row("late", 9), row("early", 2)].into();
        shell.update(cx, |shell, _| {
            shell
                .controller
                .apply_sidebar(&sidebar.to_string())
                .expect("a sidebar");
        });
        let focused = |cx: &mut VisualTestContext, chord: &str| {
            cx.simulate_keystrokes(chord);
            shell.read_with(cx, |shell, _| {
                shell.controller.workspaces().focused().map(str::to_owned)
            })
        };
        let before = focused(cx, "alt-g");

        let got = [focused(cx, "alt-space"), focused(cx, "alt-space")];

        assert_ne!(before, Some("early".to_owned()));
        assert_eq!(got, [Some("early".to_owned()), Some("late".to_owned())]);
    }

    #[gpui::test]
    fn a_workspace_that_leaves_the_list_takes_its_held_state(cx: &mut TestAppContext) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let (shell, cx) = bare_shell(cx);

        let held = shell.update(cx, |shell, cx| {
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            let listed = shell.controller.workspaces().cards()[0].ws.clone();
            shell.diffs.set_cap(2);
            for ws in [listed.as_str(), "gone"] {
                shell.shells.insert(ws.to_owned());
                shell.diffs.ensure(ws);
            }
            shell.root_composer();
            shell.forget_unlisted();

            (
                [listed.as_str(), "gone"]
                    .map(|ws| (shell.shells.contains(ws), shell.diffs.has(ws))),
                shell.composers.contains_key(ORCHESTRATOR),
            )
        });

        assert_eq!(held, ([(true, true), (false, false)], true));
    }

    /// Own workspaces in this order, each with its attention group.
    fn listed(rows: &[(&str, &str)]) -> String {
        let rows: Vec<_> = rows
            .iter()
            .map(|(ws, group)| {
                serde_json::json!({"ws": ws, "agent": {"state": "idle"}, "repos": [], "iceboxed": false,
                    "blocked": false, "group": group})
            })
            .collect();

        serde_json::json!({ "workspaces": rows }).to_string()
    }

    fn shown_ws(shell: &Shell) -> Option<String> {
        shell
            .controller
            .workspaces()
            .focused_listed()
            .map(str::to_owned)
    }

    #[gpui::test]
    fn the_first_list_shows_the_waiting_workspace_and_a_later_one_keeps_it(
        cx: &mut TestAppContext,
    ) {
        let (shell, cx) = bare_shell(cx);

        let (first, later, expanded) = shell.update(cx, |shell, cx| {
            let one = listed(&[("idle", "idle"), ("asks", "waiting-for-input")]);
            shell.take_sidebar(&one, cx).expect("reads");
            let first = shown_ws(shell);
            let two = listed(&[("idle", "waiting-for-input"), ("asks", "idle")]);
            shell.take_sidebar(&two, cx).expect("reads");

            (first, shown_ws(shell), !shell.controller.collapsed())
        });

        assert_eq!(first.as_deref(), Some("asks"));
        assert_eq!(later.as_deref(), Some("asks"));
        assert!(expanded);
    }

    #[gpui::test]
    fn losing_the_only_shown_workspace_shows_another(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);

        let shown = shell.update(cx, |shell, cx| {
            let one = listed(&[("a", "idle"), ("b", "idle")]);
            shell.take_sidebar(&one, cx).expect("reads");
            let two = listed(&[("b", "idle")]);
            shell.take_sidebar(&two, cx).expect("reads");

            shown_ws(shell)
        });

        assert_eq!(shown.as_deref(), Some("b"));
    }

    #[gpui::test]
    fn the_fleet_tab_moves_to_what_needs_you_and_a_picked_workspace_stays(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        let fleet = SCREENS
            .iter()
            .find(|row| row.screen == Screen::Fleet)
            .expect("a row");

        shell.update(cx, |shell, cx| {
            let one = listed(&[("idle", "idle"), ("asks", "waiting-for-input")]);
            shell.take_sidebar(&one, cx).expect("reads");
        });
        let picked = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.follow(Goto::Workspace("idle".to_owned()), window, cx);

                shown_ws(shell)
            })
        });
        let clicked = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.show_screen(fleet, window, cx);

                shown_ws(shell)
            })
        });

        assert_eq!(picked.as_deref(), Some("idle"));
        assert_eq!(clicked.as_deref(), Some("asks"));
    }

    #[gpui::test]
    fn the_tab_that_takes_over_from_a_removed_workspace_has_a_terminal(cx: &mut TestAppContext) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
        without["workspaces"]
            .as_array_mut()
            .expect("rows")
            .retain(|row| row["ws"] != "ws2");
        let (shell, cx) = bare_shell(cx);

        shell.update(cx, |shell, cx| {
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            shell.controller.open_workspace("ws2");
            shell.take_sidebar(&without.to_string(), cx).expect("reads");
        });
        cx.run_until_parked();
        let started = shell.update(cx, |shell, _| {
            let id = session_id("ws1", shell.kind_of("ws1"));

            !matches!(shell.terminals.view(&id), Err(message) if message == "Not started")
        });

        assert!(started);
    }

    #[gpui::test]
    fn an_agent_read_swaps_the_exited_pane_for_its_replacement(cx: &mut TestAppContext) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        cx.executor().allow_parking();
        let root = PathBuf::from("/tmp").join(format!("obg-swap-{}", std::process::id()));
        std::fs::remove_dir_all(&root).unwrap_or_default();
        let _host = crate::test_ptyd::fake_host(&root, [crate::test_ptyd::Attach::Exit]);
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            shell.terminals = Terminals::new(root.clone(), Theme::darcula());
            shell.terminals.ensure("ws1", PaneKind::Claude, cx);
        });
        let begun = Instant::now();
        while !shell.read_with(cx, |shell, _| shell.terminals.is_over("agent-ws1")) {
            assert!(begun.elapsed() < Duration::from_secs(5), "no exit");
            cx.run_until_parked();
            std::thread::yield_now();
        }

        shell.update(cx, |shell, cx| {
            let changed = Event::Read(ViewKey::Agent("ws1".to_owned()), Ok("busy".to_owned()));
            shell.on_event(changed, cx);
        });
        cx.run_until_parked();

        assert!(shell.read_with(cx, |shell, _| shell.terminals.type_into("agent-ws1", "")));
        std::fs::remove_dir_all(&root).expect("removes");
    }

    #[gpui::test]
    fn a_focus_move_on_the_orchestrator_screen_attaches_no_workspace_terminal(
        cx: &mut TestAppContext,
    ) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
        without["workspaces"]
            .as_array_mut()
            .expect("rows")
            .retain(|row| row["ws"] != "ws2");
        let (shell, cx) = bare_shell(cx);

        shell.update(cx, |shell, cx| {
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            shell.controller.open_workspace("ws2");
            shell.overlay = Overlay::Tab(Tab::Orchestrator);
            shell.take_sidebar(&without.to_string(), cx).expect("reads");
        });
        cx.run_until_parked();
        let attached = shell.update(cx, |shell, _| {
            let id = session_id("ws1", shell.kind_of("ws1"));
            shell.terminals.has(&id)
        });

        assert!(!attached);
    }

    #[gpui::test]
    fn the_orchestrators_model_is_sent_only_once_its_restart_is_confirmed(cx: &mut TestAppContext) {
        const AGENT: &str = include_str!("../../../proto/fixtures/gui/gui-agent.waiting.json");
        let mut view: serde_json::Value = serde_json::from_str(AGENT).expect("json");
        let setting = serde_json::json!({"value": "opus", "source": "role"});
        view["settings"] = serde_json::json!({"model": setting, "effort": setting});
        let (shell, cx) = bare_shell(cx);
        let sent = |cx: &mut VisualTestContext| shell.update(cx, |shell, _| shell.actions.sent());
        let choose = |cx: &mut VisualTestContext| {
            shell.update_in(cx, |shell, window, cx| {
                shell.overlay = Overlay::Tab(Tab::Orchestrator);
                shell.apply_orchestrator(&view.to_string(), cx);
                shell.click_picker(ORCHESTRATOR, window, cx);
                shell.picker_press(
                    PickerPress::Choose(agent_picker::Field::Model, "haiku"),
                    window,
                    cx,
                );
            });
            cx.run_until_parked();
        };

        choose(cx);
        let asked = sent(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let cancelled = sent(cx);
        choose(cx);
        cx.simulate_keystrokes("enter");
        // a focused button is pressed when the key comes up
        cx.simulate_event(gpui::KeyUpEvent {
            keystroke: gpui::Keystroke::parse("enter").expect("a key"),
        });
        cx.run_until_parked();
        let confirmed = sent(cx);

        assert_eq!((asked, cancelled, confirmed), (0, 0, 1));
    }

    #[gpui::test]
    fn a_composer_with_nothing_to_draw_for_the_new_focus_attaches_its_terminal(
        cx: &mut TestAppContext,
    ) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let mut without: serde_json::Value = serde_json::from_str(SIDEBAR).expect("json");
        without["workspaces"]
            .as_array_mut()
            .expect("rows")
            .retain(|row| row["ws"] != "ws2");
        let (shell, cx) = bare_shell(cx);

        shell.update(cx, |shell, cx| {
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            shell.controller.open_workspace("ws2");
            shell.overlay = Overlay::Composer;
            shell.take_sidebar(&without.to_string(), cx).expect("reads");
        });
        cx.run_until_parked();
        let attached = shell.update(cx, |shell, _| {
            let id = session_id("ws1", shell.kind_of("ws1"));
            shell.terminals.has(&id)
        });

        assert!(attached);
    }

    #[gpui::test]
    fn each_side_hides_maximizes_and_comes_back_by_mouse_and_key(cx: &mut TestAppContext) {
        use Shows::{Both, Left, Right};
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();
        let saved = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            layout_file::load(root.path()).split.shows
        };
        let click = |cx: &mut VisualTestContext, button: &'static str| {
            let at = cx.debug_bounds(button).expect(button).center();
            cx.simulate_click(at, gpui::Modifiers::default());
            saved(cx)
        };
        let press = |cx: &mut VisualTestContext, key: &str| {
            cx.simulate_keystrokes(key);
            saved(cx)
        };

        let seen = [
            click(cx, "left-hide"),
            click(cx, "left-show"),
            click(cx, "right-hide"),
            click(cx, "right-show"),
            click(cx, "right-maximize"),
            click(cx, "split-restore"),
            click(cx, "left-maximize"),
            click(cx, "split-restore"),
            press(cx, "alt-a"),
            press(cx, "alt-a"),
            press(cx, "alt-d"),
            press(cx, "alt-d"),
            press(cx, "alt-z"),
            press(cx, "alt-z"),
            press(cx, "alt-z"),
            press(cx, "alt-d"),
            press(cx, "alt-z"),
        ];

        let kept = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.go_to("ws1", window, cx);
                (shell.diff_column.split.shows, shell.diff_workspace())
            })
        });

        assert_eq!(kept, (Right, Some("ws1".to_owned())));
        assert_eq!(
            seen,
            [
                Right, Both, Left, Both, Right, Both, Left, Both, Right, Both, Both, Left, Both,
                Left, Both, Both, Right
            ]
        );
    }

    #[gpui::test]
    fn a_diff_on_the_left_hides_and_comes_back_by_key(cx: &mut TestAppContext) {
        use Shows::{Both, Left, Right};
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell.diff_column.sides = Sides::default().picked(Side::Left, Content::Diff);
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();

        let seen = ["alt-d", "alt-d", "alt-d", "alt-a", "alt-d"].map(|key| {
            cx.simulate_keystrokes(key);
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| {
                (
                    shell.diff_column.split.shows,
                    shell.diff_workspace().is_some(),
                )
            })
        });

        assert_eq!(
            seen,
            [
                (Both, true),
                (Right, false),
                (Both, true),
                (Left, true),
                (Right, false)
            ]
        );
    }

    #[gpui::test]
    fn what_draws_on_the_agent_side_brings_it_back_and_a_covered_pane_keeps_it(
        cx: &mut TestAppContext,
    ) {
        use Shows::{Both, Right};
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();
        let shows = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| shell.diff_column.split.shows)
        };

        cx.simulate_keystrokes("alt-a");
        let hidden = shows(cx);
        cx.simulate_keystrokes("ctrl-alt-c");
        let resumed = shows(cx);
        cx.simulate_keystrokes("alt-a");
        cx.update(|window, cx| shell.update(cx, |shell, cx| shell.leader_shell(window, cx)));
        let led = shows(cx);
        cx.simulate_keystrokes("alt-a");
        cx.update(|window, cx| shell.update(cx, |shell, cx| shell.open_more(window, cx)));
        let menu = shows(cx);
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.more.open = None;
                shell.toggle_agent(window, cx);
            });
        });
        cx.run_until_parked();
        let covered = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.overlay = Overlay::Tab(Tab::Orchestrator);
                shell.toggle_agent(window, cx);
                (shell.diff_column.split.shows, shell.overlay.covers())
            })
        });

        assert_eq!(
            (hidden, resumed, led, menu, covered),
            (Right, Both, Both, Both, (Right, true))
        );
    }

    #[gpui::test]
    fn a_turn_opens_the_full_diff_and_the_leader_keeps_a_side_shell(cx: &mut TestAppContext) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.diff_column.sides = Sides::default().picked(Side::Right, Content::Shell);
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();

        let seen = shell.update_in(cx, |shell, window, cx| {
            shell.leader_shell(window, cx);
            let flagged = shell.shells.contains("ws1");
            shell.show_turn_diff("ws1", 1, None, cx);
            (flagged, shell.full_diff().map(str::to_owned))
        });

        assert_eq!(seen, (false, Some("ws1".to_owned())));
    }

    #[gpui::test]
    fn picking_the_other_sides_content_swaps_them_and_saves_it(cx: &mut TestAppContext) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell.diff_column.sides = Sides::default();
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();

        let pick = cx.debug_bounds("side-left-picker").expect("a picker");
        cx.simulate_click(pick.center(), gpui::Modifiers::default());
        cx.run_until_parked();
        let open = shell.read_with(cx, |shell, _| shell.more.sides.open.is_some());
        cx.simulate_keystrokes("down down enter");
        cx.run_until_parked();
        let shown = shell.read_with(cx, |shell, _| shell.diff_column.sides);

        assert_eq!(
            (open, shown, layout_file::load(root.path()).sides),
            (
                true,
                Sides::default().picked(Side::Left, Content::Diff),
                shown
            )
        );
    }

    #[gpui::test]
    fn dragging_the_divider_resizes_the_split_and_a_double_click_resets_it(
        cx: &mut TestAppContext,
    ) {
        const SIDEBAR: &str = include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json");
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell.diff_column.split = Split::default();
            shell.take_sidebar(SIDEBAR, cx).expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();
        let width = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| shell.diff_column.px)
        };
        let drag_to = |cx: &mut VisualTestContext, left: f32| {
            let from = cx.debug_bounds("split-handle").expect("a handle").center();
            let to = gpui::point(px(left), from.y);
            let held = Some(MouseButton::Left);
            cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
            cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
        };

        let before = width(cx);
        drag_to(cx, 1000.0);
        let dragged = width(cx);
        let saved = layout_file::load(root.path()).split != Split::default();
        drag_to(cx, 1599.0);
        let narrowest = width(cx);
        let handle = cx.debug_bounds("split-handle").expect("a handle").center();
        cx.simulate_event(gpui::MouseDownEvent {
            position: handle,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(MouseUpEvent {
            position: handle,
            button: MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        let reset = width(cx);
        let from = cx.debug_bounds("split-handle").expect("a handle").center();
        let to = gpui::point(px(1000.0), from.y);
        cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), gpui::Modifiers::default());
        cx.simulate_resize(gpui::size(px(900.0), px(900.0)));
        cx.run_until_parked();
        cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
        cx.run_until_parked();
        let saved_without_split = layout_file::load(root.path()).split != Split::default();

        assert_eq!(
            (
                before,
                dragged,
                saved,
                narrowest,
                reset,
                saved_without_split
            ),
            (432.0, 600.0, true, 320.0, 432.0, true)
        );
    }

    #[gpui::test]
    fn typing_under_the_thread_sends_the_message_to_the_orchestrator(cx: &mut TestAppContext) {
        let dir = PathBuf::from("/tmp").join(format!("obg-root-say-{}", std::process::id()));
        let (daemon, posted) =
            crate::test_obd::fake_obd(&dir, r#"{"id":"act-1","status":"ok"}"#, "{}");
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            shell.chat.enabled = true;
            shell.root.clone_from(&dir);
            shell.daemon = Some(daemon);
            shell.thread_read(Ok(r#"{"events":[{"type":"user","text":"hi"}]}"#.to_owned()));
            cx.notify();
        });

        cx.simulate_keystrokes("f1");
        shell.update(cx, |shell, _| shell.cover = Cover::Gallery);
        cx.simulate_keystrokes("n o enter escape");
        cx.simulate_keystrokes("g o ? enter");
        cx.run_until_parked();

        let stayed = cx.debug_bounds("orchestrator-thread").is_some()
            && cx.debug_bounds("orchestrator-prompt").is_some();
        let sent: Vec<_> = posted
            .lock()
            .expect("lock")
            .iter()
            .filter(|body| body["action"] == "send")
            .map(|body| body["args"].clone())
            .collect();
        std::fs::remove_dir_all(&dir).unwrap_or_default();
        assert_eq!(
            (stayed, sent),
            (
                true,
                vec![serde_json::json!({ "workspace": "@root", "text": "go?" })]
            )
        );
    }

    #[gpui::test]
    fn the_orchestrator_screen_draws_the_thread_and_enter_returns_to_the_terminal(
        cx: &mut TestAppContext,
    ) {
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            shell.chat.enabled = true;
            let said = r#"{"events":[{"type":"user","text":"hi"}]}"#;
            shell.thread_read(Ok(said.to_owned()));
            cx.notify();
        });
        let mut after = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            cx.debug_bounds("orchestrator-thread").is_some()
        };
        let opened = [after("f1"), after("enter")];
        shell.update(cx, |shell, cx| {
            shell.thread = OrchestratorThread::default();
            let grown = r#"{"events":[{"type":"tool-start","id":"t1","name":"Bash"}]}"#;
            shell.thread_read(Ok(grown.to_owned()));
            cx.notify();
        });
        cx.run_until_parked();
        let arrived = cx.debug_bounds("orchestrator-thread").is_some();

        assert_eq!((opened, arrived), ([true, false], false));
    }

    #[gpui::test]
    fn a_digit_on_the_thread_answers_the_pending_question(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.simulate_keystrokes("f1");
        shell.update(cx, |shell, cx| {
            shell.chat.enabled = true;
            let asked = r#"{"events":[{"type":"tool-start","id":"q1","name":"AskUserQuestion","input":"{\"questions\":[{\"question\":\"Go?\",\"options\":[{\"label\":\"Yes\"}]}]}"}]}"#;
            shell.thread = OrchestratorThread::default();
            shell.thread_read(Ok(asked.to_owned()));
            shell.thread.show_terminal(false);
            cx.notify();
        });
        cx.run_until_parked();
        let listed = cx.debug_bounds("orchestrator-choice-2").is_some();
        shell.update(cx, |shell, _| shell.cover = Cover::Gallery);
        cx.simulate_keystrokes("1");
        cx.run_until_parked();
        let covered = shell.update(cx, |shell, _| {
            shell.cover = Cover::None;
            shell.notice.clone()
        });
        cx.simulate_keystrokes("1");
        cx.run_until_parked();
        let told = shell.update(cx, |shell, _| newest_error(shell));
        cx.simulate_keystrokes("a 1");
        cx.run_until_parked();
        let drafting = shell.read_with(cx, |shell, _| shell.notice.clone());

        assert_eq!(
            (listed, covered, told.as_deref(), drafting),
            (true, None, Some(NO_ORCHESTRATOR), None)
        );
    }

    #[gpui::test]
    fn the_running_count_in_the_status_bar_opens_the_running_screen(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        shell.update(cx, |shell, cx| {
            shell.running_apps = Some(2);
            cx.notify();
        });
        cx.run_until_parked();
        let count = cx.debug_bounds("status-apps").expect("a count");

        cx.simulate_click(count.center(), gpui::Modifiers::default());
        cx.run_until_parked();

        let open = shell.update(cx, |shell, _| shell.open_tab());
        assert_eq!(open, Some(Tab::Running));
    }

    #[gpui::test]
    fn go_to_on_a_main_row_opens_its_repo_on_the_repos_screen(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        let apps = include_str!("../../../proto/fixtures/gui/gui-apps.full.json");
        shell.update_in(cx, |shell, window, cx| {
            shell.toggle_tab(Tab::Running, window, cx);
            assert!(shell.running.model.apply(&Ok(apps.to_owned())));
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("6 j g");
        cx.run_until_parked();

        let (open, marked) = shell.update(cx, |shell, _| {
            (shell.open_tab(), shell.repos.marked.clone())
        });
        let listed = cx.debug_bounds("repos-web").is_some();
        assert_eq!(
            (open, marked.as_deref(), listed),
            (Some(Tab::Repos), Some("web"), true)
        );
    }

    #[gpui::test]
    fn main_ci_in_the_status_bar_opens_the_repos_screen(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            let one = r#"{"workspaces":[],"mains":[{"repo":"app","state":"failing"}]}"#;
            shell.controller.apply_sidebar(one).expect("reads");
            cx.notify();
        });
        cx.run_until_parked();
        let main = cx.debug_bounds("status-main-app").expect("main CI");

        cx.simulate_click(main.center(), gpui::Modifiers::default());
        cx.run_until_parked();

        let open = shell.update(cx, |shell, _| shell.open_tab());
        let listed = cx.debug_bounds("repos-app").is_some();
        assert_eq!((open, listed), (Some(Tab::Repos), true));
    }

    #[gpui::test]
    fn a_rail_count_opens_the_fleet_on_its_first_workspace(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            controller
                .apply_sidebar(include_str!(
                    "../../../proto/fixtures/gui/gui-sidebar.full.json"
                ))
                .expect("reads the fixture");
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        shell.update(cx, |shell, _| shell.controller.hover("ws1", true));
        cx.simulate_keystrokes("f1");
        cx.run_until_parked();
        let still_held = shell.update(cx, |shell, _| shell.controller.hover("ws1", false));
        // The Orchestrator, then Work: each draws the rail and each count leads to Fleet.
        let opened = ["f1", "f4"].map(|screen| {
            shell.update(cx, |shell, _| shell.controller.open_workspace("ws1"));
            cx.simulate_keystrokes(screen);
            cx.run_until_parked();
            let count = cx.debug_bounds("rail-iceboxed").expect("a count");

            shell.update(cx, |shell, _| shell.controller.hover("ws1", true));
            cx.simulate_click(count.center(), gpui::Modifiers::default());
            cx.run_until_parked();

            shell.update(cx, |shell, _| {
                let selected = shell.controller.workspaces().selected();
                let selected = selected.map(|card| card.ws.clone());
                let held = shell.controller.hover("ws1", false);
                let collapsed = shell.controller.collapsed();
                (shown_ws(shell), selected, held, shell.open_tab(), collapsed)
            })
        });

        let ws2 = || Some("ws2".to_owned());
        let fleet = (ws2(), ws2(), false, None, false);
        assert_eq!((still_held, opened), (false, [fleet.clone(), fleet]));

        shell.update(cx, |shell, cx| {
            let read = listed(&[("asks", "waiting-for-input"), ("ice", "iceboxed")]);
            shell.take_sidebar(&read, cx).expect("reads");
        });
        cx.simulate_keystrokes("f1");
        cx.run_until_parked();
        let centres = [
            "rail-plate-asks",
            "rail-iceboxed-icon",
            "rail-iceboxed-count",
        ]
        .map(|part| cx.debug_bounds(part).map(|bounds| bounds.center().x));

        // Half of the rail's width inside its border.
        assert_eq!(centres, [Some(px(25.5)); 3]);
    }

    #[gpui::test]
    fn an_armada_head_folds_its_workspaces_and_its_rail_plate_opens_one(cx: &mut TestAppContext) {
        let (shell, cx) = bare_shell(cx);
        shell.update(cx, |shell, cx| {
            let read = listed(&[("one", "idle"), ("two", "idle")]);
            shell.take_sidebar(&read, cx).expect("reads");
            let armadas = serde_json::json!({"armadas": [{"name": "night", "mode": "pr",
                "paused": false, "items": [{"key": "app#1", "repo": "app", "id": "1",
                    "title": "t", "status": "running", "workspace": "one"}]}]});
            assert!(shell.controller.apply_armadas(&armadas.to_string()));
            cx.notify();
        });
        cx.run_until_parked();
        let click = |cx: &mut VisualTestContext, part: &'static str| {
            let at = cx.debug_bounds(part).expect("drawn").center();
            cx.simulate_click(at, gpui::Modifiers::default());
            cx.run_until_parked();
        };

        click(cx, "armada-night");
        let shown = shell.update(cx, |shell, _| {
            let selected = shell.tabs.armada_shown().selected().map(str::to_owned);
            (shell.open_tab(), selected)
        });
        assert_eq!(shown, (Some(Tab::Armada), Some("night".to_owned())));
        click(cx, "armada-night");
        let folded = cx.debug_bounds("card-one").is_none();
        click(cx, "armada-night");
        click(cx, "card-one");
        let opened = shell.update(cx, |shell, _| shown_ws(shell));
        shell.update(cx, |shell, cx| {
            shell.controller.open_workspace("two");
            shell.controller.toggle_sidebar();
            cx.notify();
        });
        cx.run_until_parked();
        click(cx, "rail-armada-night");
        let from_rail = shell.update(cx, |shell, _| shown_ws(shell));

        let one = Some("one".to_owned());
        assert_eq!((folded, opened, from_rail), (true, one.clone(), one));
    }

    #[gpui::test]
    fn the_empty_screen_button_and_the_fixture_scenario_open_the_orchestrator(
        cx: &mut TestAppContext,
    ) {
        let dir = std::env::temp_dir().join(format!("obg-ask-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));

        let mut open = |stub: Option<ob_gui_fixture::Server>, click: bool| {
            let theme = theme.clone();
            let mut made = None;
            let (_, cx) = cx.add_window_view(|window, cx| {
                let launch = Launch {
                    started: Instant::now(),
                    options: Options {
                        exit_after_first_frame: false,
                        report_first_frame: false,
                        idle_seconds: None,
                        visit_rounds: 0,
                        watch_theme: false,
                    },
                    theme,
                    settings: Settings { sock: None },
                    stub,
                    theme_changes: None,
                };
                let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
                let shell =
                    cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
                made = Some(shell.clone());
                gpui_component::Root::new(shell, window, cx)
            });
            let shell = made.expect("a shell");
            cx.run_until_parked();
            if click {
                shell.update(cx, |shell, cx| {
                    shell.list_state = ListState::Ready;
                    shell.link = ServerLink::new(Server::Connecting);
                    cx.notify();
                });
                cx.run_until_parked();
                let button = cx.debug_bounds("ask-orchestrator").expect("a button");
                cx.simulate_click(button.center(), gpui::Modifiers::default());
                cx.run_until_parked();
                let clicked = shell.read_with(cx, |shell, _| shell.open_tab());
                cx.simulate_keystrokes("alt-1 f3");
                cx.run_until_parked();
                return (clicked, shell.read_with(cx, |shell, _| shell.open_tab()));
            }
            (shell.read_with(cx, |shell, _| shell.open_tab()), None)
        };

        let clicked = open(None, true);
        let server = ob_gui_fixture::Server::start(&dir.join("obd.sock"), Scenario::Orchestrator)
            .expect("starts");
        let scenario = open(Some(server), false);

        let _removed = std::fs::remove_dir_all(&dir);
        assert_eq!(
            (clicked, scenario),
            (
                (Some(Tab::Orchestrator), Some(Tab::Prs)),
                (Some(Tab::Orchestrator), None)
            )
        );
    }

    #[gpui::test]
    fn change_levels_edits_the_mapping_until_saved_or_escaped(cx: &mut TestAppContext) {
        let sock = PathBuf::from("/tmp").join(format!("obg-levels-{}.sock", std::process::id()));
        let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
        let (shell, cx) = bare_shell(cx);
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
                shell.toggle_tab(Tab::Work, window, cx);
            });
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("m");
        cx.run_until_parked();
        let press = |cx: &mut VisualTestContext, press| {
            cx.update(|window, cx| {
                shell.update(cx, |shell, cx| shell.press_levels(press, window, cx));
            });
            cx.run_until_parked();
        };
        let editing = |cx: &mut VisualTestContext| {
            shell.update(cx, |shell, cx| {
                shell
                    .levels_fields
                    .as_ref()
                    .map(|fields| fields[2].read(cx).value().to_string())
            })
        };

        press(cx, LevelsPress::Change);
        let opened = editing(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let escaped = editing(cx);
        press(cx, LevelsPress::Change);
        press(cx, LevelsPress::Save);
        let refused = editing(cx);
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let left = editing(cx);
        press(cx, LevelsPress::Change);
        shell.update(cx, |shell, cx| shell.reread_mapped(true, cx));
        let saved = editing(cx);
        std::fs::remove_file(&sock).unwrap_or_default();

        assert_eq!(
            (opened, escaped, refused, left, saved),
            (
                Some("Feature".to_owned()),
                None,
                Some("Feature".to_owned()),
                None,
                None
            )
        );
    }

    #[gpui::test]
    fn the_ticket_filter_takes_typing_until_escape_or_enter(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            let shell = cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), window, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_tab(Tab::Work, window, cx));
        });
        cx.run_until_parked();

        cx.simulate_keystrokes("/");
        cx.run_until_parked();
        cx.simulate_input("label:ui");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.run_until_parked();
        let entered = shell.update(cx, |shell, _| shell.tabs.work().filter().to_owned());
        cx.simulate_input("x");
        cx.run_until_parked();
        let after_enter = shell.update(cx, |shell, _| shell.tabs.work().filter().to_owned());

        cx.simulate_keystrokes("/");
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let escaped = shell.update(cx, |shell, cx| {
            (
                shell.tabs.work().filter().to_owned(),
                shell.work_filter.read(cx).value().to_string(),
            )
        });

        cx.simulate_keystrokes("/");
        cx.run_until_parked();
        cx.simulate_keystrokes("f2");
        cx.run_until_parked();
        assert!(cx.update(|window, cx| shell.read(cx).focus.is_focused(window)));

        assert_eq!(
            (entered, after_enter, escaped),
            (
                "label:ui".to_owned(),
                "label:ui".to_owned(),
                (String::new(), String::new())
            )
        );
    }

    #[test]
    fn what_focus_leaves_out_is_counted_in_files_and_lines() {
        assert_eq!(
            [hidden_label(1, 1), hidden_label(0, 4)],
            ["1 file, 1 line hidden", "0 files, 4 lines hidden"]
        );
    }

    #[test]
    fn a_question_mark_is_text_only_while_a_field_has_the_keyboard() {
        let cases: [(Overlay, &[Field], bool); 10] = [
            (Overlay::None, &[], false),
            (Overlay::None, &[Field::Popup], true),
            (Overlay::None, &[Field::Filter], true),
            (Overlay::Composer, &[], true),
            (Overlay::Review, &[], false),
            (Overlay::Review, &[Field::Note], true),
            (Overlay::Proposals, &[], false),
            (Overlay::Proposals, &[Field::Change], true),
            (Overlay::Requests, &[Field::Note], false),
            (Overlay::Requests, &[Field::Denial], true),
        ];

        for (overlay, open, expect) in cases {
            assert_eq!(is_typing(overlay, open), expect, "{open:?}");
        }
    }

    #[gpui::test]
    fn the_right_drawer_is_dragged_reset_and_opened_again_from_the_saved_layout(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, _| {
            shell.root = root.path().to_path_buf();
            shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
            shell.controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
            shell
                .controller
                .apply_sidebar(include_str!(
                    "../../../proto/fixtures/gui/gui-sidebar.full.json"
                ))
                .expect("reads the fixture");
            shell.controller.open_workspace("ws1");
        });
        cx.simulate_keystrokes("alt-r");
        cx.run_until_parked();
        let right_edge = |cx: &mut VisualTestContext| {
            cx.run_until_parked();
            let handle = cx.debug_bounds("right-handle").expect("a handle").center();
            (1600.0 - f32::from(handle.x)).round()
        };

        let before = right_edge(cx);
        let from = cx.debug_bounds("right-handle").expect("a handle").center();
        let to = gpui::point(px(1000.0), from.y);
        let held = Some(MouseButton::Left);
        cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
        cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
        cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
        let dragged = right_edge(cx);
        let saved = layout_file::load(root.path());
        cx.simulate_keystrokes("alt-r");
        cx.run_until_parked();
        let shut = layout_file::load(root.path()).right.shows;
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.drawers.right = saved.right;
                shell.reopen_right_drawer(window, cx);
                cx.notify();
            });
        });
        let reopened = right_edge(cx);
        let left_on_list = shell.read_with(cx, |shell, _| shell.panel_left());
        let handle = cx.debug_bounds("right-handle").expect("a handle").center();
        for click_count in [2, 2] {
            cx.simulate_event(gpui::MouseDownEvent {
                position: handle,
                button: MouseButton::Left,
                click_count,
                ..Default::default()
            });
            cx.simulate_event(MouseUpEvent {
                position: handle,
                button: MouseButton::Left,
                click_count,
                ..Default::default()
            });
        }
        let reset = right_edge(cx);

        assert!(left_on_list);
        assert_eq!(
            (before, dragged, saved.right.shows, shut, reopened, reset),
            (432.0, 600.0, Some(RightPanel::Requests), None, 600.0, 432.0)
        );
    }

    #[gpui::test]
    fn the_turns_and_top_drawers_drag_persist_and_give_way_in_a_narrow_window(
        cx: &mut TestAppContext,
    ) {
        let root = tempfile::tempdir().expect("a root");
        std::fs::create_dir_all(root.path().join(".overbridge")).expect("meta");
        let (shell, cx) = bare_shell(cx);
        cx.simulate_resize(gpui::size(px(1600.0), px(900.0)));
        shell.update(cx, |shell, cx| {
            shell.root = root.path().to_path_buf();
            shell
                .take_sidebar(
                    include_str!("../../../proto/fixtures/gui/gui-sidebar.full.json"),
                    cx,
                )
                .expect("reads");
            shell.controller.open_workspace("ws1");
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("alt-n");
        cx.run_until_parked();
        let drag = |cx: &mut VisualTestContext, handle: &'static str, by: (f32, f32)| {
            let from = cx.debug_bounds(handle).expect("a handle").center();
            let to = gpui::point(px(f32::from(from.x) + by.0), px(f32::from(from.y) + by.1));
            let held = Some(MouseButton::Left);
            cx.simulate_mouse_down(from, MouseButton::Left, gpui::Modifiers::default());
            cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
            cx.simulate_mouse_move(to, held, gpui::Modifiers::default());
            cx.simulate_mouse_up(to, MouseButton::Left, gpui::Modifiers::default());
            cx.run_until_parked();
        };

        drag(cx, "left-handle", (50.0, 0.0));
        drag(cx, "bottom-handle", (0.0, -40.0));
        let kept = layout_file::load(root.path());
        let fits = |cx: &mut VisualTestContext, width: f32| {
            shell.read_with(cx, |shell, _| {
                let sizes = layout(width, 900.0, 360, 300, Column::List);
                shell.left_fit(sizes, width)
            })
        };
        let wide = fits(cx, 1600.0);
        let beside_column = fits(cx, 1280.0);
        let focused = fits(cx, 850.0);
        shell.update(cx, |shell, _| shell.focus_turns(false));
        let blurred = fits(cx, 850.0);
        cx.simulate_keystrokes("alt-n alt-n");
        cx.run_until_parked();
        let shut = layout_file::load(root.path()).left;
        cx.simulate_resize(gpui::size(px(850.0), px(900.0)));
        cx.simulate_keystrokes("alt-r");
        cx.run_until_parked();
        cx.simulate_keystrokes("alt-n");
        cx.run_until_parked();
        cx.simulate_keystrokes("alt-r");
        cx.run_until_parked();
        let asked_again = shell.read_with(cx, |shell, _| (shell.overlay, shell.turns_focused()));

        assert!(asked_again == (Overlay::Requests, false));
        assert!(kept.left.open && kept.bottom.open);
        assert_eq!(
            (kept.left.size, kept.bottom.size.is_some()),
            (Some(350.0), true)
        );
        assert_eq!(
            (wide, beside_column, focused, blurred, shut.open),
            (
                Fit::Beside(350.0),
                Fit::Beside(240.0),
                Fit::Over,
                Fit::Hidden,
                false
            )
        );
    }

    #[gpui::test]
    fn alt_r_opens_the_panel_beside_the_pane_on_the_selected_workspace(cx: &mut TestAppContext) {
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
        controller
            .apply_sidebar(include_str!(
                "../../../proto/fixtures/gui/gui-sidebar.full.json"
            ))
            .expect("reads the fixture");
        let ws = controller.workspaces().cards()[0].ws.clone();
        controller.open_workspace(&ws);
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme,
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let reborrowed = &mut *window;
            let shell =
                cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        let rows = include_str!("../../../proto/fixtures/gui/gui-requests.full.json")
            .replacen("\"ws1\"", "\"other\"", 1)
            .replacen("\"ws1\"", &format!("\"{ws}\""), 1);
        let shown = |shell: &Shell| {
            (
                shell.overlay.is_panel(),
                shell.overlay.covers(),
                shell.requests.waiting_in(&ws),
                shell.requests.cursor(),
            )
        };

        shell.update(cx, |shell, _| {
            shell.requests = RequestsHost::new(std::env::temp_dir(), None, false);
        });
        cx.simulate_keystrokes("alt-r");
        shell.update(cx, |shell, _| shell.requests.apply(Ok(rows)));
        let opened = shell.read_with(cx, |shell, _| shown(shell));
        let press = |cx: &mut VisualTestContext, top_focused: bool| {
            shell.update(cx, |shell, _| shell.top_focused = top_focused);
            cx.simulate_keystrokes("k");
            shell.read_with(cx, |shell, _| shell.requests.cursor())
        };
        let moved = [press(cx, true), press(cx, false)];
        cx.simulate_keystrokes("alt-r");
        let closed = shell.read_with(cx, |shell, _| shell.overlay.is_panel());

        assert_eq!((opened, closed), ((true, false, 1, 1), false));
        assert_eq!(moved, [1, 0]);

        cx.simulate_keystrokes("alt-r");
        cx.run_until_parked();
        let mut armed = |height: f32| {
            cx.simulate_resize(gpui::size(px(1600.0), px(height)));
            cx.run_until_parked();
            cx.simulate_keystrokes("escape a");
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| shell.requests.wants_escape())
        };

        assert_eq!([armed(1000.0), armed(160.0)], [true, false]);
        assert!(armed(1000.0));

        cx.simulate_keystrokes("escape");
        cx.run_until_parked();
        let once = cx
            .debug_bounds("request-button-0")
            .expect("a button")
            .center();
        cx.simulate_click(once, gpui::Modifiers::default());
        cx.run_until_parked();
        cx.simulate_event(gpui::MouseDownEvent {
            position: once,
            click_count: 2,
            ..Default::default()
        });
        cx.simulate_event(MouseUpEvent {
            position: once,
            click_count: 2,
            ..Default::default()
        });
        cx.run_until_parked();
        let repeated = shell.read_with(cx, |shell, _| shell.requests.wants_escape());

        shell.update(cx, |shell, cx| {
            shell.press_request("escape", cx);
            shell.cover = Cover::Gallery;
            shell.press_request("a", cx);
        });
        let covered = shell.read_with(cx, |shell, _| shell.requests.wants_escape());

        assert_eq!([repeated, covered], [true, false]);

        assert_proposal_clicks(&shell, cx);
    }

    /// The proposals panel by mouse, in the window the requests test built.
    fn assert_proposal_clicks(shell: &Entity<Shell>, cx: &mut VisualTestContext) {
        shell.update(cx, |shell, _| {
            shell.cover = Cover::None;
            shell.proposals = ProposalsHost::new(std::env::temp_dir(), None, false);
        });
        cx.simulate_keystrokes("alt-r alt-p");
        shell.update(cx, |shell, cx| {
            let rows = include_str!("../../../proto/fixtures/gui/gui-proposals.full.json");
            shell.proposals.apply(Ok(rows.to_owned()));
            cx.notify();
        });
        cx.simulate_resize(gpui::size(px(1600.0), px(1000.0)));
        cx.run_until_parked();
        let mut click = |selector: &'static str| {
            let at = cx.debug_bounds(selector).expect(selector).center();
            cx.simulate_click(at, gpui::Modifiers::default());
            cx.run_until_parked();
            shell.read_with(cx, |shell, _| {
                (shell.proposals.wants_escape(), shell.proposals.writing())
            })
        };

        // Approve, cancel it, then note the added line under the three header lines of the diff.
        assert_eq!(
            [
                click("proposal-button-0"),
                click("proposal-button-1"),
                click("proposal-line-4")
            ],
            [(true, false), (false, false), (true, true)]
        );
    }

    #[gpui::test]
    fn a_workspace_tab_loads_its_column_and_reads_again_off_the_ui_thread(cx: &mut TestAppContext) {
        const DIFF: &str = r#"{"repos":[{"repo":"repo","diff":"diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-one\n+two\n"}]}"#;
        let dir = PathBuf::from("/tmp").join(format!("obg-column-{}", std::process::id()));
        let (daemon, posted) = crate::test_obd::fake_obd(&dir, "{}", DIFF);
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let mut controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
        controller
            .apply_sidebar(include_str!(
                "../../../proto/fixtures/gui/gui-sidebar.full.json"
            ))
            .expect("reads the fixture");
        let ws = controller.workspaces().cards()[0].ws.clone();
        controller.open_workspace(&ws);
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme: theme.clone(),
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let reborrowed = &mut *window;
            let shell =
                cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        let files = |shell: &mut Shell| shell.diffs.get(&ws).map(|pane| pane.state().files().len());

        shell.update(cx, |shell, cx| {
            shell.diffs = Diffs::new(dir.clone(), theme.clone(), Some(daemon));
            shell.diff_column.read = None;
            cx.notify();
        });
        cx.run_until_parked();
        let loaded = shell.update(cx, |shell, _| files(shell));

        shell.update(cx, |shell, cx| {
            if let Some(pane) = shell.diffs.get(&ws) {
                pane.set_files(Vec::new(), Vec::new());
            }
            let changed = Event::Read(ViewKey::Agent(ws.clone()), Ok("busy".to_owned()));
            shell.on_event(changed, cx);
        });
        cx.run_until_parked();
        let reloaded = shell.update(cx, |shell, _| files(shell));

        let scope = |shell: &mut Shell| shell.diffs.scope(&ws);
        let asked = shell.update(cx, |shell, cx| {
            shell.switch_scope(&ws, Scope::Uncommitted, cx);
            scope(shell)
        });
        cx.run_until_parked();
        let switched = shell.update(cx, |shell, _| scope(shell));

        let kept = shell.update(cx, |shell, cx| {
            shell.switch_error = Some(("other".to_owned(), "failed".to_owned()));
            shell.switch_scope(&ws, Scope::Uncommitted, cx);
            cx.notify();
            shell.switch_error.clone()
        });
        cx.run_until_parked();
        let still = shell.update(cx, |shell, _| shell.switch_error.take());

        let turn_asked = shell.update(cx, |shell, cx| {
            shell.show_turn_diff(&ws, 1, None, cx);
            scope(shell)
        });
        cx.run_until_parked();
        let turn_shown = shell.update(cx, |shell, _| scope(shell));

        let posts = || posted.lock().expect("lock").len();
        let posting = shell.update(cx, |shell, cx| {
            shell.apply_patch(&ws, PatchAction::Stage, "patch", cx);
            posts()
        });
        cx.run_until_parked();
        let landed = posts();
        std::fs::remove_dir_all(&dir).unwrap_or_default();

        assert_eq!((loaded, reloaded), (Some(1), Some(1)));
        assert_eq!((asked, switched), (Scope::Branch, Scope::Uncommitted));
        assert_eq!((turn_asked, turn_shown), (Scope::Uncommitted, Scope::Turn));
        assert_eq!((posting, landed), (0, 1));
        assert_eq!(still, kept);
    }

    #[gpui::test]
    fn the_reviews_screen_reads_the_selected_reviews_diff_and_d_fills_the_window(
        cx: &mut TestAppContext,
    ) {
        let sock = PathBuf::from("/tmp").join(format!("obg-rd-{}.sock", std::process::id()));
        let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme: theme.clone(),
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let reborrowed = &mut *window;
            let shell =
                cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
                shell.toggle_tab(Tab::Prs, window, cx);
            });
        });
        cx.run_until_parked();
        let read = shell.update(cx, |shell, _| {
            shell.review_diff.pane().is_some_and(|pane| pane.rows() > 1)
        });
        cx.simulate_keystrokes("shift-d");
        cx.run_until_parked();
        let full = shell.update(cx, |shell, _| shell.review_diff.full());
        let away = shell.update(cx, |shell, _| shell.controller.collapsed());
        cx.simulate_keystrokes("shift-d f2");
        cx.run_until_parked();
        let back = shell.update(cx, |shell, _| shell.controller.collapsed());
        cx.simulate_keystrokes("f4");
        cx.run_until_parked();
        let compact = cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.press_in_list("v", window, cx);
                shell.controller.compact()
            })
        });

        assert_eq!(
            (read, full, away, back, compact),
            (true, true, true, false, true)
        );
    }

    #[gpui::test]
    fn a_suggestions_button_posts_its_start(cx: &mut TestAppContext) {
        let sock = PathBuf::from("/tmp").join(format!("obg-picks-{}.sock", std::process::id()));
        let _server = ob_gui_fixture::Server::start(&sock, Scenario::Full).expect("binds");
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme: theme.clone(),
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let reborrowed = &mut *window;
            let shell =
                cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| {
                shell.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
                shell.toggle_tab(Tab::Work, window, cx);
            });
        });
        cx.run_until_parked();
        let noted = |shell: &mut Shell| {
            shell
                .tabs
                .work()
                .picks()
                .map(|found| !found.picks[0].notes.is_empty())
        };
        let before = shell.update(cx, |shell, _| noted(shell));

        let button = cx
            .debug_bounds("work-pick-start-0")
            .expect("a button")
            .center();
        cx.simulate_click(button, gpui::Modifiers::default());
        cx.run_until_parked();
        let after = shell.update(cx, |shell, _| noted(shell));
        std::fs::remove_file(&sock).unwrap_or_default();

        assert_eq!((before, after), (Some(false), Some(true)));
    }

    #[gpui::test]
    fn the_perf_window_key_reads_the_new_window_and_reload_needs_a_server(cx: &mut TestAppContext) {
        let sock = PathBuf::from("/tmp").join(format!("obg-perf-{}.sock", std::process::id()));
        let _server = ob_gui_fixture::Server::start(&sock, Scenario::Errors).expect("binds");
        let theme = Theme::darcula();
        cx.update(|cx| kit::init(&theme, cx));
        let controller = Controller::new(Workspaces::new(Vec::new()), Vec::new(), false);
        let mut made = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let launch = Launch {
                started: Instant::now(),
                options: Options {
                    exit_after_first_frame: false,
                    report_first_frame: false,
                    idle_seconds: None,
                    visit_rounds: 0,
                    watch_theme: false,
                },
                theme: theme.clone(),
                settings: Settings { sock: None },
                stub: None,
                theme_changes: None,
            };
            let reborrowed = &mut *window;
            let shell =
                cx.new(|cx| Shell::new(launch, controller, cx.focus_handle(), reborrowed, cx));
            made = Some(shell.clone());
            gpui_component::Root::new(shell, window, cx)
        });
        let shell = made.expect("a shell");
        cx.update(|window, cx| {
            shell.update(cx, |shell, cx| shell.toggle_tab(Tab::Perf, window, cx));
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("r");
        cx.run_until_parked();
        let without_server = shell.update(cx, |shell, _| newest_error(shell));

        shell.update(cx, |shell, _| {
            shell.daemon = Some(Daemon::new(sock.clone(), Duration::from_secs(2)));
        });
        cx.simulate_keystrokes("w");
        cx.run_until_parked();
        let notes = shell.update(cx, |shell, _| {
            format!("{:?}", shell.tabs.perf_shown().notes())
        });
        std::fs::remove_file(&sock).unwrap_or_default();

        assert_eq!(without_server.as_deref(), Some(DOWN));
        assert!(
            notes.contains("fails every read"),
            "the new window was read: {notes}"
        );
    }
}
