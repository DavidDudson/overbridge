use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::Write as _;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, ClickEvent, ClipboardItem, Context, Div, Entity,
    FocusHandle, FontFeatures, IntoElement, KeyDownEvent, Render, ScrollHandle, SharedString,
    Stateful, Subscription, Task, WeakEntity, Window, div, px, rgb,
};
use gpui::{
    Focusable as _, InteractiveElement as _, ParentElement as _, StatefulInteractiveElement as _,
    Styled as _,
};
use gpui_component::WindowExt as _;
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{Icon, Sizable as _};
use jiff::tz::TimeZone;
use ob_action::Scope;
use ob_browser::{Backing, SlotAction};
use ob_gui_api::metrics::{size, space, text};
use ob_gui_api::{
    Activity, Key, KeyOutcome, Modifiers, Pane as _, Row, Size, Target, Theme, Token, key_name,
};
use ob_gui_chat::ChatSection;
use ob_gui_diff_gpui::{DiffPane, Effect, OnPick, Pick, SCOPES, scope_label};
use ob_gui_views::{
    ActionCall, DiffTarget, FetchError, GuiViewsSection, ViewLine, start_call, std_duration,
};
use ob_proto::gui::{LocalWork, WorkRow};
use ob_terminal_gpui::{PaneKind, session_id};

use crate::actions::{Actions, DOWN};
use crate::card_menu::{Choice as MenuChoice, more, pull_request};
use crate::changes::Change;
use crate::chords::{
    CHORDS, TabMove, is_close_tab, is_help, is_leave, is_next_waiting, is_open_editor, is_resume,
    is_toggle_composer, is_toggle_diff, is_toggle_perf, is_toggle_proposals, is_toggle_requests,
    is_toggle_review, is_toggle_shell, is_toggle_top, is_toggle_turns, plain_alt, tab_move,
    under_agent,
};
use crate::composer_host::{ComposerHost, Send};
use crate::controller::{Controller, MORE_KEY, OPEN_PALETTE, Outcome, TOGGLE_SIDEBAR_KEY};
use crate::controls::button::{Button, Variant};
use crate::controls::icon_button::IconButton;
use crate::controls::segmented_control::SegmentedControl;
use crate::daemon::Daemon;
use crate::diffs::{Diffs, Loaded, Loader};
use crate::disconnected_banner::{Banner, banner};
use crate::empty_state;
use crate::fonts::Typeset as _;
use crate::frame_stats::FrameStats;
use crate::key_groups::Place;
use crate::layout::{Layout, TopRow, layout};
use crate::lines_view;
use crate::lucide::Lucide;
use crate::options::Options;
use crate::overlays::command_palette::{self, CommandPalette};
use crate::overlays::context_menu::{Dropped, Entry, Item};
use crate::overlays::notification::{Chosen, NoticeStack};
use crate::overlays::shortcuts::Shortcuts;
use crate::overlays::tooltip::Tooltip;
use crate::palette_model::{self, Choice};
use crate::pane_frame::PaneFrame;
use crate::proposals_host::{self, ProposalsHost};
use crate::rail;
use crate::removal;
use crate::removal_view;
use crate::requests_host::{Job, RequestsHost};
use crate::review_host::{self, ReviewHost};
use crate::screens::{self, SCREENS};
use crate::server_link::ServerLink;
use crate::server_log;
use crate::sidebar::view_caption;
use crate::status_bar::{self, Server, StatusBar, StatusFacts};
use crate::tab_strip::TabItem;
use crate::tabs::{Reader, Tab, Tabs};
use crate::terminals::{Terminals, root_from, split_target};
use crate::title_bar::TitleBar;
use crate::top_host::TopHost;
use crate::top_state::TopState;
use crate::top_view;
use crate::turns_host::TurnsHost;
use crate::work_bar::work_bar;
use crate::worker::{self, Event, Link, Settings, Signal, open_link};
use crate::workspace_list::{self, ListState, Shown};
use crate::{component_gallery, gallery, kit, stub};
use ob_gui_views::ViewKey;

/// The space around the shell's own messages.
const PAD: f32 = 8.0;
/// How many palette choices show under "Recent".
const RECENTS: usize = 5;
/// The palette command that shows the shortcuts sheet.
pub(crate) const SHORTCUTS: &str = "app/shortcuts";
/// How far one move key scrolls the shortcuts sheet.
const SHEET_STEP: f32 = 60.0;
/// Where the notices sit, from the window's right and bottom edges, so they clear the composer.
const NOTICES_RIGHT: f32 = 12.0;
const NOTICES_BOTTOM: f32 = 68.0;
/// The height of the strip over a diff that switches its scope.
const DIFF_HEADER: u16 = size::CONTROL + 2 * space::S4;
const LOCAL_READ: Duration = Duration::from_secs(60);
const REMOVAL_LIMIT: Duration = Duration::from_secs(610);
/// How long a bench run lets the window settle before its idle hold starts.
const SETTLE: Duration = Duration::from_secs(3);
/// How long a bench run waits after the hold before it prints, so the sampler's last reading finds the process alive.
const REPORT_GRACE: Duration = Duration::from_secs(5);

/// What the focused view of a diff leaves out.
fn hidden_label(files: usize, lines: u64) -> String {
    let file = if files == 1 { "file" } else { "files" };
    let line = if lines == 1 { "line" } else { "lines" };
    format!("{files} {file}, {lines} {line} hidden")
}

/// Reads the diff of `loader`'s workspace on a background thread; `None` when the shell is gone.
fn load_task(loader: Option<Loader>, cx: &AsyncApp) -> Task<Option<Result<Loaded, String>>> {
    cx.background_executor()
        .spawn(async move { loader.map(|loader| loader.load()) })
}

fn local_task(daemon: Daemon, ws: String, cx: &AsyncApp) -> Task<Result<LocalWork, String>> {
    cx.background_executor()
        .spawn(async move { removal::read(&daemon.within(LOCAL_READ), &ws) })
}

/// Hands a loaded diff to the shell; false once the shell is gone.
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

/// Applies each saved theme to the shell, until the shell is gone or the watch ends.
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

/// Hands each event of the pane's threads to the shell, until the shell is gone or the threads end.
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

/// What the window starts with.
pub(crate) struct Launch {
    pub(crate) started: Instant,
    pub(crate) options: Options,
    pub(crate) theme: Theme,
    pub(crate) settings: Settings,
    /// The stub daemon the window runs against, when `OB_GUI_STUB` or `--demo` asked for one.
    pub(crate) stub: Option<ob_gui_fixture::Server>,
    /// Each good save of the theme file, when the watch is on.
    pub(crate) theme_changes: Option<async_channel::Receiver<Theme>>,
}

/// The root view of the window.
/// What the shell draws over the focused tab's pane.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Requests,
    Proposals,
    Review,
    Composer,
    /// An orchestration tab other than the requests.
    Tab(Tab),
}

/// An opened command palette.
struct PaletteState {
    choices: BTreeMap<String, Choice>,
    _picked: Subscription,
}

/// Whether a dialog, such as the palette, lies over the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Closed,
    Open,
}

/// What is drawn over the whole window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cover {
    None,
    Gallery,
    Shortcuts,
}

#[derive(Default)]
struct Removals {
    reading: Option<String>,
    leaving: HashSet<String>,
}

pub(crate) struct Shell {
    started: Instant,
    options: Options,
    theme: Theme,
    controller: Controller,
    settings: Settings,
    /// The stub daemon the window runs against; dropping it removes its socket.
    stub: Option<ob_gui_fixture::Server>,
    /// What is drawn over the window.
    cover: Cover,
    /// Where the gallery is scrolled to.
    gallery_scroll: ScrollHandle,
    list_scroll: ScrollHandle,
    dialog: Dialog,
    /// Where the shortcuts sheet is scrolled to.
    shortcuts_scroll: ScrollHandle,
    /// The sheet was opened by `?`, so the shell had the keyboard and keeps it when the sheet closes.
    shortcuts_by_key: bool,
    /// The task that applies each saved theme; dropping it stops the watch from reaching the window.
    _theme_task: Option<Task<()>>,
    /// The `gui-views` section as the server served it at start.
    section: GuiViewsSection,
    /// Where actions the list keys ask for are posted.
    actions: Actions,
    removals: Removals,
    /// A line under the workspace list: a prompt for the next key, or why an action failed.
    notice: Option<String>,
    /// The notices of workspaces that changed, over the window.
    notices: Entity<NoticeStack>,
    /// Runs a notice's Go there.
    _chosen: Subscription,
    /// The command palette last opened, and what each of its entries does.
    palette: Option<PaletteState>,
    /// The ids of the palette entries chosen since the window opened, newest first.
    recents: Vec<SharedString>,
    focus: FocusHandle,
    reported: bool,
    stats: FrameStats,
    /// The bench run's timeline: settle, hold, report, quit.
    bench: Option<Task<()>>,
    top: Option<TopState>,
    /// The thread that follows the workspace list on the server; dropping it stops it.
    /// Why the workspace list cannot be filled: the server is away, replied badly or was never named.
    list_state: ListState,
    /// How the list's change stream stands, and when it last sent a frame.
    link: ServerLink,
    heard: Rc<Cell<Option<Instant>>>,
    list: Option<(Link, Task<()>)>,
    top_focused: bool,
    terminals: Terminals,
    /// Workspaces whose tab shows the shell instead of the agent.
    shells: HashSet<String>,
    /// The editor session each workspace's tab shows over its pane, until the editor exits.
    editors: HashMap<String, Vec<String>>,
    diffs: Diffs,
    /// The requests pane, drawn over the tab while its orchestration tab is open.
    requests: RequestsHost,
    /// The proposals pane, drawn over the tab while it is open.
    proposals: ProposalsHost,
    /// The local-review pane, drawn over the tab while it is open.
    review: ReviewHost,
    overlay: Overlay,
    /// The chat section: the composer exists only when it is enabled.
    chat: ChatSection,
    /// What a composer needs to post, and the composer of each workspace that has opened one.
    root: std::path::PathBuf,
    daemon: Option<Daemon>,
    /// The other orchestration tabs' panes.
    tabs: Tabs,
    work_filter: Entity<InputState>,
    tab_actions: Arc<Mutex<Actions>>,
    composers: HashMap<String, ComposerHost>,
    /// Workspaces whose tab shows the diff pane.
    diff_open: HashSet<String>,
    more: MoreMenu,
    /// Workspaces whose editor was opened from the diff: the diff comes back, reloaded, when it exits.
    diff_return: HashSet<String>,
    /// The file and line the diff's last key asked to edit, until the key handler opens it.
    edit_request: Option<(usize, Option<usize>)>,
    /// Why the diff of the focused tab could not be loaded.
    diff_error: Option<String>,
    /// Why the last scope switch of a workspace's diff failed; the diff it showed stays up.
    switch_error: Option<(String, String)>,
    /// The title last given to the window, so the platform is told only when it changes.
    title: String,
    /// The reload loop of each workspace whose diff is in follow mode. Dropping a task stops its loop.
    follows: HashMap<String, Task<()>>,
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
        let mut terminals = Terminals::new(root.clone(), launch.theme.clone());
        let section = launch
            .settings
            .sock
            .as_ref()
            .map_or_else(GuiViewsSection::default, |sock| worker::load_section(sock));
        if let Some(sock) = launch.settings.sock.as_ref() {
            terminals.attach_agents(
                section
                    .agent_attach
                    .then(|| Daemon::new(sock.clone(), std_duration(section.config_timeout))),
            );
        }
        let daemon = launch.settings.sock.clone().map(|sock| {
            Daemon::new(
                sock,
                std_duration(GuiViewsSection::default().request_timeout),
            )
        });
        let tab_actions = Arc::new(Mutex::new(Actions::new(root.clone(), daemon.clone())));
        let requests = RequestsHost::new(root.clone(), daemon.clone(), under_agent());
        let proposals = ProposalsHost::new(root.clone(), daemon.clone(), under_agent());
        let review = ReviewHost::new(root.clone(), daemon.clone());
        let chat = launch
            .settings
            .sock
            .as_deref()
            .map_or_else(ChatSection::default, worker::load_chat);
        let list = worker::start(None, &launch.settings).map(|link| {
            let listening = listen(link.events.clone(), cx);
            (link, listening)
        });
        let notices = cx.new(|cx| NoticeStack::new(&launch.theme, cx));
        let chosen = cx.subscribe_in(&notices, window, |shell, _, Chosen(ws), window, cx| {
            shell.go_to(ws, window, cx);
        });
        Self {
            notices,
            _chosen: chosen,
            work_filter: Self::work_filter_field(window, cx),
            palette: None,
            recents: Vec::new(),
            list_state: launch.settings.sock.as_ref().map_or_else(
                || ListState::Failed("no server socket: OB_GUI_SOCKET is unset, start the window with `overbridge gui`".to_owned()),
                |_| ListState::Loading,
            ),
            link: ServerLink::new(if launch.settings.sock.is_some() {
                Server::Connecting
            } else {
                Server::Disconnected
            }),
            heard: Rc::default(),
            list,
            started: launch.started,
            stub: launch.stub,
            cover: Cover::None,
            gallery_scroll: ScrollHandle::new(),
            list_scroll: ScrollHandle::new(),
            dialog: Dialog::Closed,
            shortcuts_scroll: ScrollHandle::new(),
            shortcuts_by_key: false,
            _theme_task: launch.theme_changes.map(|changes| watch_themes(changes, cx)),
            requests,
            proposals,
            review,
            overlay: Overlay::None,
            chat,
            composers: HashMap::new(),
            diffs: Diffs::new(root.clone(), launch.theme.clone(), daemon.clone()),
            actions: Actions::new(root.clone(), daemon.clone()),
            root,
            daemon,
            tabs: Tabs::default(),
            tab_actions,
            diff_open: HashSet::new(),
            more: MoreMenu::default(),
            diff_return: HashSet::new(),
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
            removals: Removals::default(),
            notice: None,
            focus,
            reported: false,
            stats: FrameStats::default(),
            bench: None,
            top: None,
            top_focused: false,
            shells: HashSet::new(),
            editors: HashMap::new(),
            terminals,
        }
    }

    /// The pane a workspace's tab shows: the agent, or the shell after Alt-S.
    fn kind_of(&self, workspace: &str) -> PaneKind {
        if self.shells.contains(workspace) {
            PaneKind::Shell
        } else {
            PaneKind::Claude
        }
    }

    /// Switch the focused tab between the agent and the shell.
    fn toggle_shell(&mut self) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if !self.shells.remove(&workspace) {
            self.shells.insert(workspace);
        }
    }

    /// Open the file named by `OB_GUI_EDIT` (`path[:line]`) in an editor over the focused tab. The diff view's
    /// "open in editor" will call the same path with the file and line of its cursor.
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

    /// Open `file` at `line` in an editor over the tab of `workspace`; false when the editor did not start.
    fn start_editor(
        &mut self,
        workspace: &str,
        (file, line): (&Path, Option<u32>),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let id = self.terminals.open_editor(workspace, (file, line), cx);
        if let Some(message) = self.terminals.take_failure(&id) {
            writeln!(
                std::io::stderr(),
                "ob-gui: editor {}: {message}",
                file.display()
            )
            .unwrap_or_default();
            return false;
        }
        let stack = self.editors.entry(workspace.to_owned()).or_default();
        if !stack.contains(&id) {
            stack.push(id);
        }
        self.focus_tab(window, cx);
        true
    }

    /// The diff's "open in editor": the file under its cursor opens in an editor over the tab, and the diff comes
    /// back reloaded when the editor exits.
    fn edit_from_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some((file, line)) = self.edit_request.take() else {
            return;
        };
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let Some(path) = self.diffs.file_path(&workspace, file) else {
            return;
        };
        let line = line.and_then(|number| u32::try_from(number).ok());
        self.diff_open.remove(&workspace);
        if self.start_editor(&workspace, (&path, line), window, cx) {
            self.diff_return.insert(workspace);
        } else {
            self.diff_open.insert(workspace);
        }
    }

    /// Close the editor of the focused tab once its program has exited, back to the pane under it.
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
            if self.diff_return.remove(&workspace) {
                self.reopen_diff(&workspace, window, cx);
            } else {
                self.focus_tab(window, cx);
            }
        }
    }

    /// Show the diff of `workspace` again, reloaded so it holds what the editor saved.
    fn reopen_diff(&mut self, workspace: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.diff_error = None;
        self.switch_error = None;
        match self.diffs.open(workspace) {
            Ok(_) => {
                self.diff_open.insert(workspace.to_owned());
                window.focus(&self.focus, cx);
            }
            Err(message) => {
                self.diff_error = Some(message);
                self.focus_tab(window, cx);
            }
        }
    }

    /// The session the focused tab shows: its editor when one is open, else the agent or the shell.
    fn session_of(&mut self, workspace: &str, cx: &mut App) -> String {
        if let Some(id) = self.editors.get(workspace).and_then(|stack| stack.last()) {
            return id.clone();
        }
        let kind = self.kind_of(workspace);
        self.terminals.ensure(workspace, kind, cx);
        session_id(workspace, kind)
    }

    /// Show the shell and type the resume line for the focused workspace's session into it.
    fn resume_in_shell(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.shells.insert(workspace.clone());
        self.focus_tab(window, cx);
        if let Err(message) = self.terminals.resume_in_shell(&workspace) {
            writeln!(std::io::stderr(), "ob-gui: resume {workspace}: {message}")
                .unwrap_or_default();
        }
    }

    /// Alt-D: show or hide the diff of the focused tab.
    fn toggle_diff(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.focus_turns(false);
        let editing = self
            .controller
            .workspaces()
            .focused()
            .is_some_and(|workspace| self.diff_return.contains(workspace));
        if editing {
            return;
        }
        self.flip_diff();
        if self.diff_workspace().is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    /// Show or hide the diff of the focused tab; a failed load stays as the pane's message.
    fn flip_diff(&mut self) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        self.diff_error = None;
        self.switch_error = None;
        if self.diff_open.remove(&workspace) {
            return;
        }
        match self.diffs.open(&workspace) {
            Ok(_) => {
                self.diff_open.insert(workspace);
            }
            Err(message) => self.diff_error = Some(message),
        }
    }

    /// The workspace of the focused tab when its diff is showing.
    fn diff_workspace(&self) -> Option<String> {
        let workspace = self.controller.workspaces().focused()?;
        self.diff_open
            .contains(workspace)
            .then(|| workspace.to_owned())
    }

    /// Hand a key to the diff pane of the workspace; true when the pane used it.
    fn diff_key(&mut self, workspace: &str, key: &Key, cx: &Context<'_, Self>) -> bool {
        let Some(pane) = self.diffs.get(workspace) else {
            return false;
        };
        let used = pane.key(key) == KeyOutcome::Consumed;
        let effects = pane.take_effects();
        for effect in effects {
            match effect {
                Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                Effect::Edit { file, line } => self.edit_request = Some((file, line)),
                Effect::Patch { action, patch } => {
                    self.switch_error = None;
                    self.diff_error = self.diffs.apply(workspace, action, &patch).err();
                }
                Effect::Scope(scope) => self.switch_scope(workspace, scope),
                Effect::Turn(at) => {
                    self.switch_error = self
                        .diffs
                        .switch(workspace, Scope::Turn, Some(at))
                        .err()
                        .map(|message| (workspace.to_owned(), message));
                }
                Effect::Follow => self.set_follow(workspace, cx),
                Effect::None => {}
            }
        }
        used
    }

    /// Compare `scope` in the diff of `workspace`.
    fn switch_scope(&mut self, workspace: &str, scope: Scope) {
        self.switch_error = self
            .diffs
            .switch(workspace, scope, None)
            .err()
            .map(|message| (workspace.to_owned(), message));
    }

    /// Show the diff that a follow tick loaded for `workspace`, and redraw only when it changed.
    fn follow_loaded(
        &mut self,
        workspace: &str,
        loaded: Result<Loaded, String>,
        cx: &mut Context<'_, Self>,
    ) {
        if !self.diff_open.contains(workspace) {
            return;
        }
        let changed = match loaded {
            Ok(loaded) => {
                self.diff_error = None;
                let cleared = self
                    .switch_error
                    .take_if(|(failed, _)| failed == workspace)
                    .is_some();
                self.diffs.install(workspace, loaded) || cleared
            }
            Err(message) => {
                self.diff_error = Some(message);
                true
            }
        };
        if changed {
            cx.notify();
        }
    }

    /// Start or stop the loop that reloads the diff of `workspace`, as its pane's follow mode says.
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
                let source = this.update(cx, |shell, _| shell.diffs.loader(&name)).ok();
                let loaded = load_task(source, cx).await;
                alive = show_loaded(&this, &name, loaded, cx);
            }
        });
        self.follows.insert(workspace.to_owned(), task);
    }

    /// The orchestration tab shown over the pane, if any.
    const fn open_tab(&self) -> Option<Tab> {
        match self.overlay {
            Overlay::Requests => Some(Tab::Requests),
            Overlay::Tab(tab) => Some(tab),
            Overlay::None | Overlay::Proposals | Overlay::Review | Overlay::Composer => None,
        }
    }

    /// Give the keyboard to the pane of the focused tab, starting its session on first use.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        let id = self.session_of(&workspace, cx);
        if let Some(handle) = self.terminals.focus_handle(&id, cx) {
            window.focus(&handle, cx);
        }
    }

    /// Gives the keyboard back to what is on screen: the tab's terminal only when no overlay, diff or side pane has it.
    fn focus_pane(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        window.focus(&self.focus, cx);
        if self.overlay == Overlay::None
            && self.diff_workspace().is_none()
            && !self.top_focused
            && !self.turns_focused()
        {
            self.focus_tab(window, cx);
        }
    }

    /// Opens the top pane for the workspace the list just focused, unless it is already the one shown.
    fn sync_top(&mut self, cx: &Context<'_, Self>) {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            self.top = None;
            self.top_focused = false;
            return;
        };
        if self.top.as_ref().is_some_and(|top| top.host.ws() == ws) {
            return;
        }
        let link = worker::start(Some(&ws), &self.settings);
        let mut host = TopHost::new(&ws, link.as_ref().map(|link| link.commands.clone()));
        host.set_down(self.link.down());
        let listen = link.as_ref().map(|link| listen(link.events.clone(), cx));
        self.top = Some(TopState {
            host,
            turns: TurnsHost::new(&ws),
            turns_focused: false,
            scroll: ScrollHandle::new(),
            turns_scroll: ScrollHandle::new(),
            shown: None,
            link,
            _listen: listen,
        });
        self.focus_top(false);
    }

    fn focus_top(&mut self, focused: bool) {
        self.top_focused = focused;
        if focused {
            self.focus_turns(false);
        }
        if let Some(top) = self.top.as_mut() {
            top.host.focus_changed(focused);
        }
    }

    /// Alt-T: the keyboard goes to the top pane, or back to the tab's terminal.
    fn toggle_top(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top.is_none() {
            return;
        }
        if self.top_focused {
            self.focus_top(false);
            self.focus_tab(window, cx);
        } else {
            self.focus_top(true);
            window.focus(&self.focus, cx);
        }
    }

    fn turns_focused(&self) -> bool {
        self.top.as_ref().is_some_and(|top| top.turns_focused)
    }

    const fn focus_turns(&mut self, focused: bool) {
        if let Some(top) = self.top.as_mut() {
            top.turns_focused = focused;
        }
    }

    /// Alt-N: the keyboard goes to the turns panel, or back to the tab's terminal.
    fn toggle_turns(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.top.is_none() {
            return;
        }
        self.focus_top(false);
        self.focus_turns(!self.turns_focused());
        if self.turns_focused() {
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    /// Whether the turns panel used `key`; a file it opened shows its workspace's diff.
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
        let (outcome, target) = top.turns.key(key);
        if let Some(target) = target {
            top.turns_focused = false;
            self.show_turn_diff(&target);
            window.focus(&self.focus, cx);
        }

        outcome == KeyOutcome::Consumed
    }

    /// The diff of the turn the turns panel picked, on its file, when the focused tab is that workspace's.
    fn show_turn_diff(&mut self, target: &DiffTarget) {
        if self.diff_workspace().is_none() {
            self.flip_diff();
        }
        if self.diff_workspace().as_deref() == Some(target.ws.as_str()) {
            let file = (target.repo.as_str(), target.path.as_str());
            self.switch_error = self
                .diffs
                .show_turn(&target.ws, target.turn_at, file)
                .err()
                .map(|message| (target.ws.clone(), message));
        }
    }

    /// An orchestration tab over the pane, or back to the pane. Opening reads its view.
    fn toggle_tab(&mut self, tab: Tab, window: &mut Window, cx: &mut Context<'_, Self>) {
        let target = if tab == Tab::Requests {
            Overlay::Requests
        } else {
            Overlay::Tab(tab)
        };
        if self.overlay == target {
            self.overlay = Overlay::None;
            self.focus_tab(window, cx);
            return;
        }
        self.overlay = target;
        window.focus(&self.focus, cx);
        if tab == Tab::Requests {
            Self::run_job(self.requests.reader(), cx);
        } else {
            self.read_tab(tab, cx);
        }
    }

    /// Reads the view of `tab` on a background thread, then shows it.
    fn read_tab(&self, tab: Tab, cx: &Context<'_, Self>) {
        for view in tab.views() {
            self.read_view(view, cx);
        }
    }

    /// Reads one view on a background thread, then shows it.
    fn read_view(&self, view: ViewKey, cx: &Context<'_, Self>) {
        let reader = Reader::new(view, self.daemon.clone());
        cx.spawn(async move |this, cx| {
            let (key, body) = cx
                .background_executor()
                .spawn(async move { reader.run() })
                .await;
            this.update(cx, |shell, cx| shell.tab_read(&key, body, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    /// Shows a read of a tab's view, redrawing only when it changed something.
    fn tab_read(
        &mut self,
        key: &ViewKey,
        body: Result<String, FetchError>,
        cx: &mut Context<'_, Self>,
    ) {
        let suggested = match (key, &body) {
            (ViewKey::Worklist, Ok(text)) => self.controller.apply_worklist(text),
            _ => false,
        };
        if self.tabs.apply(key, body) || suggested {
            cx.notify();
        }
    }

    /// Goes to `screen`; going to the one already shown keeps it, unlike an Alt chord.
    fn show_screen(
        &mut self,
        screen: &screens::Row,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.cover = Cover::None;
        match screen.tab {
            Some(tab) if self.open_tab() != Some(tab) => self.toggle_tab(tab, window, cx),
            Some(_) => window.focus(&self.focus, cx),
            None => {
                self.overlay = Overlay::None;
                self.focus_pane(window, cx);
            }
        }
        cx.notify();
    }

    /// Goes to the screen of the tab clicked at `index` in the bar.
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

    /// Whether a text field has the keyboard, so `?` is typed into it.
    fn typing(&self) -> bool {
        let filtering = self.top_focused && self.top.as_ref().is_some_and(|top| top.host.editing());
        let popup = self.controller.prompt().is_some();
        let open: Vec<_> = [
            (popup, Field::Popup),
            (self.review.noting(), Field::Note),
            (self.proposals.writing(), Field::Change),
            (self.requests.writing(), Field::Denial),
            (filtering, Field::Filter),
        ]
        .into_iter()
        .filter_map(|(is_open, field)| is_open.then_some(field))
        .collect();

        is_typing(self.overlay, &open)
    }

    /// Where the keyboard is, for the sheet to lead with.
    fn place(&self) -> Place {
        match self.overlay {
            Overlay::Composer => Place::Composer,
            Overlay::Review if self.review.reading() => Place::Chunks,
            Overlay::Review => Place::LocalReview,
            Overlay::Proposals => Place::Proposals,
            Overlay::Requests | Overlay::Tab(Tab::Requests) => Place::Requests,
            Overlay::Tab(Tab::Work) => Place::Work,
            Overlay::Tab(Tab::Prs) => Place::Reviews,
            Overlay::Tab(Tab::Perf) => Place::Perf,
            Overlay::None if self.turns_focused() => Place::Turns,
            Overlay::None if self.top_focused => Place::Top,
            Overlay::None if self.diff_workspace().is_some() => Place::Diff,
            Overlay::None => Place::List,
        }
    }

    /// Takes a key while the shortcuts sheet is open: Escape or `?` closes it, a move key scrolls it, a screen key or chord closes it and goes on to
    /// act, and any other key is dropped.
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

    /// The window's top line: a tab for each screen, and the shortcuts button.
    fn title_bar(&self, cx: &Context<'_, Self>) -> TitleBar {
        let items = SCREENS
            .iter()
            .map(|row| TabItem::new(row.label).hint(screens::key_label(row.key)))
            .collect();
        let select = cx.entity().downgrade();
        let help = select.clone();

        TitleBar::new(items, screens::active(self.open_tab()), &self.theme)
            .on_screen(move |index, window, cx| {
                let _gone = select.update(cx, |shell, cx| shell.pick_screen(index, window, cx));
            })
            .on_help(move |_, window, cx| {
                let _gone = help.update(cx, |shell, cx| shell.toggle_shortcuts(window, cx));
            })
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
            .on_close(move |_, window, cx| {
                let _gone = shell.update(cx, |shell, cx| shell.toggle_shortcuts(window, cx));
            })
        })
    }

    /// Shows or hides the pane `overlay` names over the tab.
    fn toggle_overlay(
        &mut self,
        overlay: Overlay,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.focus_turns(false);
        match overlay {
            Overlay::Composer => self.toggle_composer(window, cx),
            Overlay::Review => self.toggle_review(window, cx),
            Overlay::Proposals => self.toggle_proposals(window, cx),
            Overlay::Requests => self.toggle_tab(Tab::Requests, window, cx),
            Overlay::Tab(tab) => self.toggle_tab(tab, window, cx),
            Overlay::None => {}
        }
    }

    /// Hands what a review job came to to the pane and runs the jobs it queued because of it.
    fn finish_review(&mut self, done: review_host::Done, cx: &mut Context<'_, Self>) {
        for next in self.review.finish(done) {
            Self::run_review_job(next, cx);
        }
        cx.notify();
    }

    /// Alt-L: the local-review pane over the tab, or back to the tab. Opening reads the list.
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

    /// Runs one effect of the review pane on a background thread, then hands it what came of it and runs what it asks next.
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

    /// Gives `key` to the review pane while it is open; true when the pane used it.
    fn review_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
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

    /// Alt-P: the proposals pane over the tab, or back to the tab. Opening reads the proposals.
    fn toggle_proposals(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.overlay = if self.overlay == Overlay::Proposals {
            Overlay::None
        } else {
            Overlay::Proposals
        };
        if self.overlay == Overlay::Proposals {
            window.focus(&self.focus, cx);
            Self::run_proposals_job(self.proposals.reader(), cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    /// Runs a decision or read of the proposals on a background thread, then shows what it came to.
    fn run_proposals_job(job: proposals_host::Job, cx: &Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            let done = cx
                .background_executor()
                .spawn(async move { job.run() })
                .await;
            this.update(cx, |shell, cx| {
                shell.proposals.finish(done);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    /// Gives `key` to the proposals pane while it is open; true when the pane used it.
    fn proposals_key(
        &mut self,
        key: &Key,
        text: Option<&str>,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let (outcome, job) = self.proposals.key(key, text);
        if let Some(job) = job {
            Self::run_proposals_job(job, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_proposals(window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    /// Alt-I: the composer of the focused workspace over its tab, or back to the tab; nothing while the chat is off.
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

    /// Posts a message on a background thread, then shows why obd refused it, if it did.
    fn run_send(ws: String, send: Send, cx: &Context<'_, Self>) {
        cx.spawn(async move |this, cx| {
            let note = cx
                .background_executor()
                .spawn(async move { send.run() })
                .await;
            this.update(cx, |shell, cx| {
                shell.finish_send(&ws, note);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    /// Shows why obd refused the last message of `ws`.
    fn finish_send(&mut self, ws: &str, note: Option<String>) {
        if let Some(host) = self.composers.get_mut(ws) {
            host.finish(note);
        }
    }

    /// Gives a key to the open composer; true when it used it.
    fn composer_key(&mut self, key: &Key, text: Option<&str>, cx: &Context<'_, Self>) -> bool {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return false;
        };
        let Some(host) = self.composers.get_mut(&ws) else {
            return false;
        };
        let (outcome, sends) = host.key(key, text);
        for send in sends {
            Self::run_send(ws.clone(), send, cx);
        }

        outcome == KeyOutcome::Consumed
    }

    /// Runs a decision or read of the requests on a background thread, then shows what it came to.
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

    fn post_tab_call(&self, call: ActionCall, cx: &Context<'_, Self>) {
        let actions = Arc::clone(&self.tab_actions);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    actions.lock().map_or_else(
                        |_| Err("actions are unavailable".to_owned()),
                        |mut actions| actions.post(&call),
                    )
                })
                .await;
            this.update(cx, |shell, cx| {
                shell.tabs.posted(result);
                cx.notify();
            })
            .unwrap_or_default();
        })
        .detach();
    }

    /// Gives `key` to the pane of the open orchestration tab; true when the pane used it.
    fn tab_key(
        &mut self,
        tab: Tab,
        keystroke: &gpui::Keystroke,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let key = &key_of(keystroke);
        let outcome = if tab == Tab::Requests {
            let (outcome, job) = self.requests.key(key, keystroke.key_char.as_deref());
            if let Some(job) = job {
                Self::run_job(job, cx);
            }
            outcome
        } else {
            let outcome = self.tabs.key(tab, key);
            if let Some(call) = self.tabs.take_call() {
                self.post_tab_call(call, cx);
            }
            outcome
        };
        if tab == Tab::Work && self.tabs.work().take_filter_focus() {
            let field = self.work_filter.focus_handle(cx);
            window.focus(&field, cx);
        }
        if outcome == KeyOutcome::Ignored && key.name == "q" {
            self.toggle_tab(tab, window, cx);
            return true;
        }

        outcome == KeyOutcome::Consumed
    }

    /// Shows a read of an overlay's view and returns None, or gives back any other event.
    fn on_overlay_read(&mut self, event: Event, cx: &mut Context<'_, Self>) -> Option<Event> {
        let changed = match event {
            Event::Read(ViewKey::Review, body) => self.review.apply(body),
            Event::Read(ViewKey::Proposals, body) => self.proposals.apply(body),
            Event::Read(ViewKey::Requests, body) => self.requests.apply(body),
            Event::Read(key @ (ViewKey::Stats | ViewKey::Prs(_)), body) => {
                self.tab_read(&key, body, cx);
                false
            }
            Event::Read(ViewKey::Worklist, body) => {
                self.tab_read(&ViewKey::Worklist, body.clone(), cx);
                return Some(Event::Read(ViewKey::Worklist, body));
            }
            other @ (Event::Read(..) | Event::Note(_) | Event::Stream(_)) => return Some(other),
        };
        if changed {
            cx.notify();
        }

        None
    }

    /// A read or note from the pane's threads: redraw only when it changed something.
    fn on_event(&mut self, event: Event, cx: &mut Context<'_, Self>) {
        let Some(event) = self.on_overlay_read(event, cx) else {
            return;
        };
        if let Event::Stream(signal) = event {
            self.on_stream(signal, cx);
            return;
        }
        if let Event::Read(ViewKey::Turns(ws), body) = event {
            let shown = self.top.as_mut().filter(|top| top.host.ws() == ws);
            if shown.is_some_and(|top| top.turns.apply(body)) {
                cx.notify();
            }
            return;
        }
        if let Event::Read(ViewKey::Sidebar, body) = &event {
            let failure = match body {
                Ok(text) => self.take_sidebar(text, cx).err(),
                Err(error) => Some(format!("server: {error}")),
            };
            if failure.is_none() {
                self.sync_top(cx);
            }
            self.set_list_state(failure.map_or(ListState::Ready, ListState::Failed), cx);
            self.suggest_when_empty(cx);
            return;
        }
        if let Event::Read(ViewKey::Worklist, Err(error)) = &event
            && self.top.is_none()
        {
            self.set_list_state(ListState::Failed(format!("server: {error}")), cx);
        }
        if let Event::Read(ViewKey::Top(ws), Ok(text)) = &event
            && self.controller.workspaces().focused() == Some(ws.as_str())
        {
            self.controller.apply_top(text).unwrap_or_default();
        }
        if self.top.as_mut().is_some_and(|top| top.host.apply(event)) {
            cx.notify();
        }
    }

    /// Reads the work list the first time the list turns out empty; later changes arrive on their own.
    fn suggest_when_empty(&self, cx: &Context<'_, Self>) {
        if self.list_state == ListState::Ready
            && self.controller.workspaces().cards().is_empty()
            && self.controller.suggested().is_empty()
        {
            self.read_view(ViewKey::Worklist, cx);
        }
    }

    /// Takes in what the change stream did; a frame alone redraws nothing, since only a tooltip shows its time.
    fn on_stream(&mut self, signal: Signal, cx: &mut Context<'_, Self>) {
        if signal == Signal::Frame {
            self.heard.set(Some(Instant::now()));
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
        if let Some(top) = self.top.as_mut() {
            top.host.set_down(down);
        }
        if !down && self.notice.as_deref() == Some(DOWN) {
            self.notice = None;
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
        self.notice = server_log::newest(&dir).map_or_else(
            || Some(format!("no server log under {}", dir.display())),
            |log| {
                open_link(&log.to_string_lossy())
                    .err()
                    .map(|error| error.to_string())
            },
        );
    }

    /// The window's bottom line. `main` in each repo and running apps are left out until something reads them.
    fn status_bar(&self) -> StatusBar {
        let limits = status_bar::limits(
            self.controller.workspaces().server(),
            status_bar::epoch_ms(),
        );

        StatusBar::new(
            StatusFacts {
                server: self.link.state(),
                heard: Rc::clone(&self.heard),
                mains: Vec::new(),
                apps: None,
                limits,
            },
            &self.theme,
        )
    }

    /// Posts and drops the notices `changes` ask for.
    fn tell(&self, changes: Vec<Change>, cx: &mut Context<'_, Self>) {
        if changes.is_empty() {
            return;
        }
        self.notices.update(cx, |notices, cx| {
            for change in changes {
                match change {
                    Change::Post(notice) => notices.post(notice, cx),
                    Change::Clear(ws) => notices.clear(&ws, cx),
                }
            }
        });
    }

    /// Opens the tab of `ws` and hands it the keyboard, as the next-waiting chord does.
    fn go_to(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.controller.open_workspace(ws) {
            return;
        }
        // Whatever covers the tab would hide the pane the keyboard goes to.
        self.overlay = Overlay::None;
        self.diff_open.remove(ws);
        self.diff_error = None;
        self.focus_top(false);
        self.focus_turns(false);
        self.sync_top(cx);
        self.focus_tab(window, cx);
        cx.notify();
    }

    /// Takes in a sidebar body, and redraws when a card changed.
    fn take_sidebar(&mut self, body: &str, cx: &mut Context<'_, Self>) -> Result<(), String> {
        let (changed, notices) = self
            .controller
            .apply_sidebar(body)
            .map_err(|error| format!("bad workspace list: {error}"))?;
        self.tell(notices, cx);
        if changed {
            cx.notify();
        }

        Ok(())
    }

    /// Takes in how the list stands, and logs a new failure on stderr.
    fn set_list_state(&mut self, state: ListState, cx: &mut Context<'_, Self>) {
        if self.list_state == state {
            return;
        }
        if let ListState::Failed(text) = &state {
            writeln!(std::io::stderr(), "ob-gui: {text}").unwrap_or_default();
        }
        self.list_state = state;
        cx.notify();
    }

    /// Whether the top pane used `key`: the pane's keys go to it while it has the keyboard.
    fn route_to_top(&mut self, key: &Key) -> bool {
        self.top_focused
            && self
                .top
                .as_mut()
                .is_some_and(|top| top.host.key(key) == KeyOutcome::Consumed)
    }

    /// Ctrl-K, taken before any pane so a focused terminal never sees it.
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
            covered: self.overlay != Overlay::None,
            server: self.link.state(),
            setup: palette_model::Setup {
                chat: self.chat.enabled,
                editor: std::env::var_os("OB_GUI_EDIT").is_some_and(|file| !file.is_empty()),
            },
            commands,
            buttons,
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
            // the dialog gives the keyboard back as it closes, so the choice runs after that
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

    /// Does what the palette entry `id` stands for.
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
            // its number as the list is now, which may not be the one the entry showed
            Choice::Workspace(ws) => match self.number_of(&ws) {
                Some(number) => self.replay(&format!("alt-{number}"), window, cx),
                None => self.go_to(&ws, window, cx),
            },
        }
        cx.notify();
    }

    /// The Alt chord's number for `ws`, when it has one.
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

    /// Presses `key` as if it were typed with the keyboard on the window.
    fn replay(&mut self, key: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(keystroke) = palette_model::keystroke(key) else {
            return;
        };
        let event = KeyDownEvent {
            keystroke,
            is_held: false,
            prefer_character_input: false,
        };
        // the button key that follows is taken wherever the keyboard is, so the leader leaves it there
        if self.on_leader(&event, window, cx) {
            return;
        }
        window.focus(&self.focus, cx);
        if !(self.on_pane_chord(&event, window, cx) || self.on_tab_chord(&event, window, cx)) {
            self.on_key(&event, window, cx);
        }
    }

    /// Presses a workspace list key, whatever pane has the keyboard.
    fn press_in_list(&mut self, key: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let Some(keystroke) = palette_model::keystroke(key) else {
            return;
        };
        let from_list = self.list_has_keyboard(window);
        self.cover = Cover::None;
        self.overlay = Overlay::None;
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

    /// The line under the workspace list.
    fn list_note(&self) -> Option<Div> {
        self.notice.as_ref().map(|message| {
            div()
                .px(px(PAD))
                .text_color(rgb(self.theme.color(Token::StatusFailed).hex()))
                .child(message.clone())
        })
    }

    /// The notices, over the panes and under the gallery and the palette.
    fn notices_layer(&self) -> Div {
        div()
            .absolute()
            .right(px(NOTICES_RIGHT))
            .bottom(px(NOTICES_BOTTOM + f32::from(size::STATUS_BAR)))
            .child(self.notices.clone())
    }

    /// The gallery over the whole window while it is open.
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

    /// Draws with `theme` from the next frame: the shell's own colours at once, open diff panes too, and terminal panes started from now on.
    fn apply_theme(&mut self, theme: Theme, cx: &mut Context<'_, Self>) {
        self.diffs.set_theme(theme.clone());
        kit::apply(&theme, cx);
        self.terminals.set_theme(theme.clone());
        self.notices
            .update(cx, |notices, _| notices.set_theme(theme.clone()));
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
            self.controller.forget_states();
            self.notice = self.stub.as_ref().map(|server| {
                server.switch(scenario);
                format!("scenario: {}", scenario.name())
            });
            return;
        }
        if let Some(top) = self.top.as_mut() {
            top.host.press(button);
        } else {
            writeln!(std::io::stderr(), "ob-gui: press {button}").unwrap_or_default();
        }
    }

    /// The overlay drawn over the pane whether or not a workspace is focused.
    fn overlay_area(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let rows = match self.overlay {
            Overlay::Review => self.review.lines(),
            Overlay::Proposals => self.proposals.lines(),
            Overlay::Requests => self.requests.lines(),
            Overlay::Tab(tab) => self.tabs.lines(tab),
            Overlay::None | Overlay::Composer => return None,
        };
        let lines = lines_view::lines(&rows, &self.theme);
        if self.overlay != Overlay::Tab(Tab::Work) {
            return Some(lines.into_any_element());
        }
        let shell = cx.entity().downgrade();
        let bar = work_bar(
            self.tabs.work().chips(),
            &self.work_filter,
            &self.theme,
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
                .child(div().flex_1().min_h_0().overflow_hidden().child(lines))
                .into_any_element(),
        )
    }

    /// The pane while there is no workspace to show: loading, or how to start one.
    fn vacant_area(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let empty = self.controller.workspaces().cards().is_empty();
        match workspace_list::shown(&self.list_state, empty, self.controller.restore())? {
            Shown::Loading => Some(empty_state::loading(&self.theme).into_any_element()),
            Shown::Restoring(restore) => {
                Some(empty_state::restoring(&self.theme, restore).into_any_element())
            }
            Shown::NoWorkspaces => {
                let open = Button::new("open-work-list", "Open the work list", &self.theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.toggle_tab(Tab::Work, window, cx);
                    }));
                let items = self.controller.suggested();
                let pressed = |item: &WorkRow, row: Div| self.suggestion_row(item, row, cx);
                let start = self.start_button(cx);
                Some(
                    empty_state::no_workspaces(&self.theme, items, &pressed, start, open)
                        .into_any_element(),
                )
            }
            Shown::Failed(_) => None,
        }
    }

    /// A suggested item's row, which starts it on a click.
    fn suggestion_row(&self, item: &WorkRow, row: Div, cx: &Context<'_, Self>) -> AnyElement {
        let hull = rgb(self.theme.color(Token::Hull).hex());
        let call = start_call(&item.repo, &item.id);

        row.id(SharedString::from(format!(
            "suggested-{}-{}",
            item.repo, item.id
        )))
        .cursor_pointer()
        .hover(move |style| style.bg(hull))
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.carry_out(Outcome::Act(call.clone()), window, cx);
            cx.notify();
        }))
        .into_any_element()
    }

    /// Starts the first suggested item; none while there is nothing to suggest.
    fn start_button(&self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let item = self.controller.suggested().first()?;
        let label = format!("Start an agent on {}", empty_state::item_name(&item.id));
        let call = start_call(&item.repo, &item.id);
        let button = Button::new("start-suggested", label, &self.theme)
            .variant(Variant::Primary)
            .disabled(self.link.down())
            .hint("1")
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.carry_out(Outcome::Act(call.clone()), window, cx);
                cx.notify();
            }));

        Some(button.into_any_element())
    }

    /// A click on the scope switch: compare `scope`, and give the keyboard back to the diff.
    fn pick_scope(
        &mut self,
        workspace: &str,
        scope: Scope,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        self.switch_scope(workspace, scope);
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// A click on the diff's bar or file list.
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
        self.focus_top(false);
        self.focus_turns(false);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Changes how the diff of `workspace` is drawn and hands the keyboard back to the shell.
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

    /// The button that widens the context of the focused diff of `workspace`, and narrows it again.
    fn context_button(&self, workspace: &str, label: String, cx: &Context<'_, Self>) -> Button {
        let shell = cx.weak_entity();
        let name = workspace.to_owned();
        Button::new("diff-context", label, &self.theme)
            .variant(Variant::Ghost)
            .on_click(move |_, window, cx| {
                shell
                    .update(cx, |shell, cx| {
                        shell.change_diff(&name, window, cx, DiffPane::toggle_relaxed);
                    })
                    .unwrap_or_default();
            })
    }

    /// The diff of `workspace` under the switch of what it compares.
    fn diff_area(&mut self, workspace: &str, cx: &Context<'_, Self>) -> Option<AnyElement> {
        let pane = self.diffs.get(workspace)?;
        let selected = SCOPES
            .iter()
            .position(|listed| *listed == pane.scope())
            .unwrap_or(0);
        let hint = pane.refused().or_else(|| pane.note());
        let hint = self
            .switch_error
            .as_ref()
            .filter(|(failed, _)| failed == workspace)
            .map(|(_, message)| message.clone())
            .or_else(|| hint.map(str::to_owned));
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
        let switch = SegmentedControl::new("diff-scope", labels, selected, &self.theme).on_select(
            move |index, window, cx| {
                let Some(scope) = SCOPES.get(index) else {
                    return;
                };
                shell
                    .update(cx, |shell, cx| shell.pick_scope(&name, *scope, window, cx))
                    .unwrap_or_default();
            },
        );
        let shell = cx.weak_entity();
        let name = workspace.to_owned();
        let view_switch =
            SegmentedControl::new("diff-view", views, usize::from(everything), &self.theme)
                .on_select(move |index, window, cx| {
                    shell
                        .update(cx, |shell, cx| {
                            shell.show_everything(&name, index == 1, window, cx);
                        })
                        .unwrap_or_default();
                });
        let context = context.map(|label| self.context_button(workspace, label, cx));
        let header = div()
            .flex()
            .flex_row()
            .flex_none()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .h(px(f32::from(DIFF_HEADER)))
            .px(px(f32::from(space::S8)))
            .child(switch)
            .child(view_switch)
            .children(context)
            .children(hint.map(|hint| {
                div()
                    .text_color(rgb(self.theme.color(Token::InkMuted).hex()))
                    .child(hint)
            }));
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

    /// The pane of the focused tab, or a line saying why there is none.
    fn pane_area(&mut self, cx: &Context<'_, Self>) -> Option<AnyElement> {
        if let Some(rows) = self.overlay_area(cx) {
            return Some(rows);
        }
        let Some(workspace) = self.controller.workspaces().focused().map(str::to_owned) else {
            return self.vacant_area(cx);
        };
        if self.overlay == Overlay::Composer
            && let Some(host) = self.composers.get_mut(&workspace)
        {
            let rows = host.lines();
            return Some(lines_view::lines(&rows, &self.theme).into_any_element());
        }
        let content = self.tab_content(&workspace, cx);

        Some(self.framed_pane(&workspace, content, cx))
    }

    fn tab_content(&mut self, workspace: &str, cx: &Context<'_, Self>) -> AnyElement {
        if let Some(message) = &self.diff_error {
            return div()
                .p(px(PAD))
                .text_color(rgb(self.theme.color(Token::StatusFailed).hex()))
                .child(format!("{workspace}: {message}"))
                .into_any_element();
        }
        if self.diff_open.contains(workspace)
            && let Some(area) = self.diff_area(workspace, cx)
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
            Err(message) => div()
                .p(px(PAD))
                .text_color(rgb(self.theme.color(Token::StatusFailed).hex()))
                .child(format!("{workspace}: {message}"))
                .into_any_element(),
        }
    }

    /// The Alt chords that show, hide or hand over a pane; true when one matched.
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

    /// The Alt chords of the tab's own panes (diff, shell, editor, resume); true when one matched.
    fn on_view_chord(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if is_toggle_diff(event) {
            self.toggle_diff(window, cx);
        } else if is_toggle_shell(event) {
            self.toggle_shell();
            self.focus_tab(window, cx);
        } else if is_open_editor(event) {
            self.open_editor(window, cx);
        } else if is_resume(event) {
            self.resume_in_shell(window, cx);
        } else {
            return false;
        }
        true
    }

    /// The Alt chords that move between, open or close tabs; true when one matched.
    fn on_tab_chord(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if is_next_waiting(event) {
            self.controller.open_next_waiting();
        } else if is_close_tab(event) {
            self.controller.close_tab();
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

    /// Brings the panes and the keyboard to the workspace now in focus.
    fn show_focused_tab(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.sync_top(cx);
        if self.diff_workspace().is_some() {
            window.focus(&self.focus, cx);
        } else {
            self.focus_tab(window, cx);
        }
    }

    fn ask_removal(&mut self, ws: String, window: &Window, cx: &Context<'_, Self>) {
        let Some(daemon) = self.daemon.clone() else {
            self.notice = Some(format!("no server to ask what {ws} holds"));
            return;
        };
        if self.removals.leaving.contains(&ws) {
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
                    Err(message) => shell.notice = Some(message),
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

    fn send_removal(&mut self, ws: &str, call: &ActionCall, cx: &mut Context<'_, Self>) {
        let pending = match self.actions.prepare(call) {
            Ok(pending) => pending.within(REMOVAL_LIMIT),
            Err(message) => {
                self.notice = Some(message);
                cx.notify();
                return;
            }
        };
        if !self.removals.leaving.insert(ws.to_owned()) {
            return;
        }
        let progress = format!("removing {ws}\u{2026}");
        let ws = ws.to_owned();
        self.notice = Some(progress.clone());
        cx.notify();
        cx.spawn(async move |this, cx| {
            let sent = cx
                .background_executor()
                .spawn(async move { pending.send() })
                .await;
            this.update(cx, |shell, cx| shell.removal_sent(&ws, sent, &progress, cx))
                .unwrap_or_default();
        })
        .detach();
    }

    fn removal_sent(
        &mut self,
        ws: &str,
        sent: Result<(), String>,
        progress: &str,
        cx: &mut Context<'_, Self>,
    ) {
        self.removals.leaving.remove(ws);
        if let Err(message) = sent {
            self.notice = Some(message);
        } else if self.notice.as_deref() == Some(progress) {
            self.notice = None;
        }
        cx.notify();
    }

    /// Does what a key press asked of the window.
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
            Outcome::Act(call) => self.notice = self.actions.post(&call).err(),
            Outcome::Remove(ws) => self.ask_removal(ws, window, cx),
            Outcome::Notice(message) => self.notice = Some(message),
            Outcome::Link(url) => cx.open_url(&url),
            Outcome::Editor(ws) => self.edit_workspace(&ws, window, cx),
            Outcome::PullRequest(ws) => self.open_pull_request(&ws, cx),
            Outcome::More => self.open_more(window, cx),
        }
    }

    fn open_more(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        if self.more.open.is_some() {
            return;
        }
        if self.overlay != Overlay::None || self.cover != Cover::None || self.open_tab().is_some() {
            self.notice = Some("no agent pane is showing".to_owned());
            return;
        }
        let focused = self.controller.workspaces().focused();
        let Some(card) = self
            .controller
            .workspaces()
            .cards()
            .iter()
            .find(|card| Some(card.ws.as_str()) == focused)
        else {
            return;
        };
        let shell = cx.entity().downgrade();
        let entries: Vec<Entry> = more(card, self.link.state())
            .into_iter()
            .map(|choice| more_entry(&card.ws, choice, shell.clone()))
            .collect();
        let ws = card.ws.clone();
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

    fn restart_from_more(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        let outcome = self.controller.restart_of(ws);
        self.notice = None;
        self.carry_out(outcome, window, cx);
        self.focus_pane(window, cx);
        cx.notify();
    }

    fn framed_pane(&mut self, ws: &str, content: AnyElement, cx: &Context<'_, Self>) -> AnyElement {
        if self.more.open.as_ref().is_some_and(|(open, _)| open != ws) {
            self.more.open = None;
        }
        let name = self.controller.leader_name().map_or_else(
            || "More".to_owned(),
            |leader| format!("More · {leader} {MORE_KEY}"),
        );
        let shell = cx.entity().downgrade();
        let button = IconButton::new("more", Lucide::Ellipsis, name, &self.theme).on_click(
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
        let header = div()
            .flex()
            .w_full()
            .items_center()
            .justify_between()
            .child(ws.to_owned())
            .child(
                div().flex().flex_col().items_end().child(button).children(
                    self.more
                        .open
                        .as_ref()
                        .map(|(_, menu)| menu.hanging(&self.theme)),
                ),
            );

        PaneFrame::new(&self.theme, header, content).into_any_element()
    }

    /// The leader chord and the button key after it, taken before any pane so a focused terminal never sees them; true
    /// when the key was part of the chord.
    fn on_leader(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        if self.overlay != Overlay::None {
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
        if self.leave_work_filter(&event.keystroke, window, cx) {
            return;
        }
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let key = key_of(keystroke);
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
        if self.overlay == Overlay::Proposals
            && self.proposals_key(&key, keystroke.key_char.as_deref(), window, cx)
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
        if self.route_to_turns(&key, window, cx) {
            cx.notify();
            return;
        }
        if self.route_to_top(&key) {
            cx.notify();
            return;
        }
        if self.open_tab().is_none()
            && let Some(workspace) = self.diff_workspace()
            && self.diff_key(&workspace, &key, cx)
        {
            self.edit_from_diff(window, cx);
            cx.notify();
            return;
        }
        self.press_list(&key, keystroke.key_char.as_deref(), window, cx);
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
        if self.overlay == Overlay::None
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

    /// Runs the bench timeline: after `SETTLE` the renders are counted for `hold`, then the counts print and the window quits.
    fn bench_timeline(hold: Duration, cx: &Context<'_, Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLE).await;
            if this.update(cx, |shell, _| shell.stats.settle()).is_err() {
                return;
            }
            cx.background_executor().timer(hold).await;
            if this.update(cx, |shell, _| shell.stats.freeze()).is_err() {
                return;
            }
            cx.background_executor().timer(REPORT_GRACE).await;
            this.update(cx, |shell, cx| {
                writeln!(std::io::stderr(), "{}", shell.stats.report()).unwrap_or_default();
                cx.quit();
            })
            .unwrap_or_default();
        })
    }

    /// What a frame needs before it is drawn: the first-frame report, the window title and the diff pane's size.
    fn prepare_frame(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) {
        self.dialog = if window.has_active_dialog(cx) {
            Dialog::Open
        } else {
            Dialog::Closed
        };
        if self.reported && !self.list_has_keyboard(window) {
            self.controller.stop_peeking();
        }
        if !self.reported {
            self.reported = true;
            let started = self.started;
            let options = self.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
            window.focus(&self.focus, cx);
            cx.on_blur(&self.focus, window, |shell, _, cx| {
                shell.focus_turns(false);
                cx.notify();
            })
            .detach();
            if let Some(seconds) = options.idle_seconds {
                self.bench = Some(Self::bench_timeline(Duration::from_secs(seconds), cx));
            }
        }
        self.close_finished_editor(window, cx);
        let title = self.controller.workspaces().title();
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        let above = if self.top.is_some() {
            self.section.top_height
        } else {
            0
        };
        if let Some(workspace) = self.diff_workspace()
            && let Some(pane) = self.diffs.get(&workspace)
        {
            pane.resized(Size {
                width: u32::from(window.viewport_size().width),
                height: u32::from(window.viewport_size().height)
                    .saturating_sub(u32::from(size::TITLE_BAR))
                    .saturating_sub(u32::from(size::PANE_HEADER))
                    .saturating_sub(u32::from(DIFF_HEADER))
                    .saturating_sub(u32::from(above)),
            });
        }
    }

    /// The line above the workspace list: the server's error, or what an empty list is for.
    fn list_status(&self) -> Option<impl IntoElement + use<'_>> {
        let empty = self.controller.workspaces().cards().is_empty();
        let (token, text) =
            match workspace_list::shown(&self.list_state, empty, self.controller.restore())? {
                Shown::Failed(error) => (Token::StatusFailed, error.to_owned()),
                Shown::NoWorkspaces => (Token::InkMuted, empty_state::LIST_HINT.to_owned()),
                Shown::Loading | Shown::Restoring(_) => return None,
            };

        Some(
            div()
                .p(px(PAD))
                .text_color(rgb(self.theme.color(token).hex()))
                .child(text),
        )
    }

    /// Whether the list has the keyboard: no pane, overlay (a tab is one), cover or palette does.
    fn list_has_keyboard(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
            && !self.top_focused
            && !self.turns_focused()
            && self.overlay == Overlay::None
            && self.cover == Cover::None
    }

    fn list_caption(&self) -> Option<String> {
        view_caption(
            self.controller.arrangement(),
            self.controller.workspaces().cards(),
            self.controller.workspaces().hidden(),
        )
    }

    /// Scrolls the list to the card the cursor was just moved to, so its hover card has a card beside it.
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
            // the caption is the list's first child when there is one
            self.list_scroll
                .scroll_to_item(index.saturating_add(usize::from(self.list_caption().is_some())));
        }
    }

    /// The workspace list; it shows its cursor only while it has the keyboard.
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

    /// The cards' pull requests whose address the PR list holds.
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

    /// Does what an entry of the context menu of `ws` asked.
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
        // a removal waits for its second key, which the list must hear, not an overlay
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

    /// An editor over the tab of `ws`, on its folder.
    fn edit_workspace(&mut self, ws: &str, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.controller.open_workspace(ws) {
            return;
        }
        self.overlay = Overlay::None;
        if self.diff_open.remove(ws) {
            self.diff_return.insert(ws.to_owned());
        }
        self.start_editor(ws, (Path::new("."), None), window, cx);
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
            None => self.notice = Some(format!("no pull request address for {ws}")),
        }
    }

    fn click_sidebar_toggle(&mut self, cx: &mut Context<'_, Self>) {
        // the chord's prompt is over once the click drops the chord
        if self.controller.awaiting_button() {
            self.notice = None;
        }
        self.controller.toggle_sidebar();
        cx.notify();
    }

    /// The button that collapses or expands the sidebar, named with the chord that does the same.
    fn sidebar_toggle(&self, cx: &Context<'_, Self>) -> IconButton {
        let (icon, action) = if self.controller.collapsed() {
            (Lucide::PanelLeftOpen, "Expand sidebar")
        } else {
            (Lucide::PanelLeftClose, "Collapse sidebar")
        };
        let name = self.controller.leader_name().map_or_else(
            || action.to_owned(),
            |leader| format!("{action} · {leader} {TOGGLE_SIDEBAR_KEY}"),
        );
        let shell = cx.entity().downgrade();

        IconButton::new("sidebar-toggle", icon, name, &self.theme).on_click(move |_, _, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.click_sidebar_toggle(cx);
            });
        })
    }

    /// The collapsed sidebar. A glyph stands for the error or note the full sidebar would spell out.
    fn rail_column(&self, cx: &Context<'_, Self>) -> Div {
        let shell = cx.entity().downgrade();
        let pick: rail::Pick = Rc::new(move |ws, window, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.go_to(ws, window, cx);
            });
        });
        let error = match &self.list_state {
            ListState::Failed(error) => Some(error),
            ListState::Loading | ListState::Ready => None,
        };
        // the leader chord's prompt is not a failure
        let note = self
            .notice
            .as_ref()
            .filter(|_| !self.controller.awaiting_button());
        let problem = error.or(note).map(|message| {
            let glyph = div().child(
                Icon::new(Lucide::CircleX)
                    .with_size(px(f32::from(size::ICON)))
                    .text_color(rgb(self.theme.color(Token::StatusFailed).hex())),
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
                &list_pointer(cx, self.listed_pull_requests(), self.link.state()),
                self.controller.restore(),
            )))
            .child(self.sidebar_toggle(cx))
    }

    /// The expanded sidebar: the workspace list and the lines under it.
    fn list_column(&self, width: f32, window: &Window, cx: &Context<'_, Self>) -> Div {
        div()
            .w(px(width))
            .h_full()
            .flex()
            .flex_col()
            .flex_none()
            .children(self.list_status())
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.workspace_list(window, cx)),
            )
            .children(self.controller.prompt().map(|line| {
                div()
                    .px(px(PAD))
                    .text_color(rgb(self.theme.color(Token::InkBright).hex()))
                    .child(format!("new workspace <repo> <id>: {line}_"))
            }))
            .children(self.list_note())
            .child(
                div()
                    .flex()
                    .flex_none()
                    .justify_end()
                    .child(self.sidebar_toggle(cx)),
            )
    }

    /// Everything under the title bar: the workspace list, then the top pane over the tab.
    fn body(&mut self, window: &Window, cx: &Context<'_, Self>) -> Div {
        let pane = self.pane_area(cx);
        let viewport = window.viewport_size();
        let sizes = layout(
            f32::from(viewport.width),
            f32::from(viewport.height),
            self.section.list_width,
            self.section.top_height,
            self.controller.collapsed(),
        );
        let prepared = self.top.as_mut().map(TopState::prepare);
        let turns = self.top.as_mut().map(|top| {
            let rows = top.turns.lines();
            if let Some(index) = rows.iter().position(|row| row.selected) {
                top.turns_scroll.scroll_to_item(index);
            }
            (rows, top.turns_scroll.clone())
        });
        let down = self.link.down();
        let top = prepared.as_ref().map(|(view, note, scroll)| {
            top_view::top(view, note.as_deref(), down, scroll, &self.theme).into_any_element()
        });
        let focus = TopFocus {
            top: self.top_focused,
            turns: self.turns_focused(),
        };
        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .child(if self.controller.collapsed() {
                self.rail_column(cx)
            } else {
                self.list_column(sizes.sidebar, window, cx)
            })
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .children(top.map(|element| top_row(&self.theme, sizes, element, turns, focus)))
                    .children(pane.map(|pane| div().flex_1().w_full().child(pane))),
            )
    }

    /// The element tree of one frame.
    fn build(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> AnyElement {
        self.prepare_frame(window, cx);
        div()
            .size_full()
            .typeset(text::LABEL)
            .font_features(FontFeatures::disable_ligatures())
            .flex()
            .flex_col()
            .track_focus(&self.focus)
            .key_context(kit::CONTEXT)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                // an open prompt takes every key, so no chord can carry the keyboard away from it
                if this.controller.prompt().is_some() {
                    return;
                }
                if this.on_palette_key(event, window, cx)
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
            .child(self.body(window, cx))
            .child(self.status_bar())
            .child(self.notices_layer())
            .children(self.gallery_layer())
            .children(self.shortcuts_layer(cx))
            .into_any_element()
    }
}

#[derive(Default)]
struct MoreMenu {
    open: Option<(String, Dropped)>,
    was_open: bool,
}

fn more_entry(ws: &str, choice: MenuChoice, shell: WeakEntity<Shell>) -> Entry {
    let ws = ws.to_owned();
    let item = Item::new(choice.label)
        .key(choice.action.key())
        .on_click(move |window, cx| {
            let _gone = shell.update(cx, |shell, cx| {
                shell.restart_from_more(&ws, window, cx);
            });
        });

    Entry::Item(match choice.reason {
        Some(reason) => item.disabled(reason),
        None => item,
    })
}

/// A text field that can be open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    /// The new-workspace prompt.
    Popup,
    /// A note on a review chunk.
    Note,
    /// A change asked of a proposal.
    Change,
    Denial,
    /// The top pane's filter, with the pane focused.
    Filter,
}

/// Whether the keyboard is in a text field. A note left open in an overlay that is not showing does not count.
fn is_typing(overlay: Overlay, open: &[Field]) -> bool {
    overlay == Overlay::Composer
        || open.iter().any(|field| match field {
            Field::Popup | Field::Filter => true,
            Field::Note => overlay == Overlay::Review,
            Field::Change => overlay == Overlay::Proposals,
            Field::Denial => matches!(overlay, Overlay::Requests | Overlay::Tab(Tab::Requests)),
        })
}

/// The key a keystroke names, with the modifiers held.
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

/// The pane an Alt chord shows or hides over the tab: I the chat composer, L the work waiting for local review, P the
/// proposals and R the requests that wait on the user.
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

/// Which half of the top row has the keyboard.
#[derive(Clone, Copy)]
struct TopFocus {
    top: bool,
    turns: bool,
}

const fn edge_of(focused: bool) -> Token {
    if focused { Token::Focus } else { Token::Line }
}

/// The top pane with the turns beside it, or whichever of the two a narrow window shows.
fn top_row(
    theme: &Theme,
    sizes: Layout,
    top: AnyElement,
    turns: Option<(Vec<ViewLine>, ScrollHandle)>,
    focus: TopFocus,
) -> Div {
    let turns_edge = edge_of(focus.turns);
    let mut edge = edge_of(focus.top);
    let (main, column) = match (sizes.turns.row(focus.turns), turns) {
        (TopRow::Both { turns_width }, turns) => (
            top,
            turns.map(|(rows, scroll)| {
                turns_column(theme, &rows, &scroll, turns_edge)
                    .w(px(turns_width))
                    .flex_none()
                    .border_l_1()
            }),
        ),
        (TopRow::TurnsOnly, Some((rows, scroll))) => {
            edge = turns_edge;
            let turns = turns_column(theme, &rows, &scroll, turns_edge).w_full();
            (turns.into_any_element(), None)
        }
        (TopRow::TopOnly | TopRow::TurnsOnly, _) => (top, None),
    };

    div()
        .h(px(sizes.top))
        .flex_none()
        .flex()
        .overflow_hidden()
        .border_b_1()
        .border_color(rgb(theme.color(edge).hex()))
        .child(div().flex_1().h_full().overflow_hidden().child(main))
        .children(column)
}

/// The list's clicks and hovers, sent on to the controller.
fn list_pointer(
    cx: &Context<'_, Shell>,
    listed: BTreeSet<(String, u64)>,
    server: Server,
) -> workspace_list::Pointer {
    let clicked = cx.entity().downgrade();
    let hovered = clicked.clone();
    let chosen = clicked.clone();

    workspace_list::Pointer {
        server,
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
            // the menu gives the keyboard back as it closes, so act after that
            window.defer(cx, move |window, cx| {
                let _gone = chosen.update(cx, |shell, cx| shell.choose(&ws, action, window, cx));
            });
        }),
        listed: Rc::new(move |repo, number| listed.contains(&(repo.to_owned(), number))),
    }
}

/// The turns panel; `edge` colours whatever border the caller adds.
fn turns_column(theme: &Theme, rows: &[ViewLine], scroll: &ScrollHandle, edge: Token) -> Div {
    div()
        .h_full()
        .overflow_hidden()
        .border_color(rgb(theme.color(edge).hex()))
        .child(lines_view::scrolled(rows, theme, scroll))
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

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<'_, Self>) -> impl IntoElement {
        let begun = Instant::now();
        let element = self.build(window, cx);
        self.stats.record(begun.elapsed());

        element
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use ob_gui_api::Workspaces;
    use pretty_assertions::assert_eq;

    use super::*;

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

        // over the shortcuts sheet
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
}
