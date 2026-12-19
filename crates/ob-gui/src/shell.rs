use std::collections::{HashMap, HashSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui::{
    App, AsyncApp, ClipboardItem, Context, FocusHandle, IntoElement, KeyDownEvent, Render, ScrollHandle,
    Task, WeakEntity, Window, div, px, rgb,
};
use gpui::{InteractiveElement as _, ParentElement as _, Styled as _};
use ob_gui_api::{Key, KeyOutcome, Modifiers, Palette, Pane as _, Size, Theme, Token};
use ob_gui_diff_gpui::Effect;
use ob_gui_views::TopView;
use ob_terminal_gpui::{PaneKind, session_id};

use crate::controller::{Controller, Outcome};
use crate::diffs::{Diffs, Loaded, load};
use crate::options::Options;
use crate::terminals::{Terminals, root_from, split_target};
use crate::top_host::TopHost;
use crate::top_view;
use crate::worker::{self, Event, Link, Settings};
use crate::workspace_list;

const PALETTE_WIDTH: f32 = 520.0;
const PALETTE_TOP: f32 = 60.0;
const PALETTE_ROWS: usize = 8;
const PALETTE_PAD: f32 = 8.0;
const LIST_WIDTH: f32 = 360.0;
/// How tall the top pane is above the terminal pane.
const TOP_HEIGHT: f32 = 300.0;

/// Loads the diff of `folder` on a background thread; `None` when the shell is gone and there is no folder.
fn load_task(folder: Option<PathBuf>, cx: &AsyncApp) -> Task<Option<Result<Loaded, String>>> {
    cx.background_executor()
        .spawn(async move { folder.map(|folder| load(&folder)) })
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

/// The top pane of the workspace in focus, with the threads that feed it. Dropping it stops them.
struct TopState {
    host: TopHost,
    scroll: ScrollHandle,
    shown: Option<usize>,
    _link: Option<Link>,
    _listen: Option<Task<()>>,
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

impl TopState {
    /// What to draw now; the list scrolls to the cursor's row when the cursor moved.
    fn prepare(&mut self) -> (TopView, Option<String>, ScrollHandle) {
        let (view, note) = self.host.view();
        let note = note.map(str::to_owned);
        if view.selected != self.shown {
            if let Some(index) = view.selected {
                self.scroll.scroll_to_item(index);
            }
            self.shown = view.selected;
        }

        (view, note, self.scroll.clone())
    }
}

/// What the window starts with.
pub(crate) struct Launch {
    pub(crate) started: Instant,
    pub(crate) options: Options,
    pub(crate) theme: Theme,
    pub(crate) settings: Settings,
}

/// The root view of the window.
pub(crate) struct Shell {
    started: Instant,
    options: Options,
    theme: Theme,
    controller: Controller,
    settings: Settings,
    focus: FocusHandle,
    reported: bool,
    top: Option<TopState>,
    top_focused: bool,
    terminals: Terminals,
    /// Workspaces whose tab shows the shell instead of the agent.
    shells: HashSet<String>,
    /// The editor session each workspace's tab shows over its pane, until the editor exits.
    editors: HashMap<String, Vec<String>>,
    diffs: Diffs,
    /// Workspaces whose tab shows the diff pane.
    diff_open: HashSet<String>,
    /// Why the diff of the focused tab could not be loaded.
    diff_error: Option<String>,
    /// The reload loop of each workspace whose diff is in follow mode. Dropping a task stops its loop.
    follows: HashMap<String, Task<()>>,
}

impl Shell {
    pub(crate) fn new(launch: Launch, controller: Controller, focus: FocusHandle) -> Self {
        let root = root_from(|name| std::env::var(name).ok());
        Self {
            started: launch.started,
            diffs: Diffs::new(root.clone(), launch.theme.clone()),
            diff_open: HashSet::new(),
            diff_error: None,
            follows: HashMap::new(),
            options: launch.options,
            theme: launch.theme,
            controller,
            settings: launch.settings,
            focus,
            reported: false,
            top: None,
            top_focused: false,
            shells: HashSet::new(),
            editors: HashMap::new(),
            terminals: Terminals::new(root),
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
        self.open_editor_at(&workspace, (&file, line), window, cx);
    }

    /// Open `file` at `line` in an editor over the tab of `workspace`.
    fn open_editor_at(
        &mut self,
        workspace: &str,
        (file, line): (&Path, Option<u32>),
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        let id = self.terminals.open_editor(workspace, (file, line), cx);
        if let Some(message) = self.terminals.take_failure(&id) {
            writeln!(
                std::io::stderr(),
                "ob-gui: editor {}: {message}",
                file.display()
            )
            .unwrap_or_default();
            return;
        }
        let stack = self.editors.entry(workspace.to_owned()).or_default();
        if !stack.contains(&id) {
            stack.push(id);
        }
        self.focus_tab(window, cx);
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
            self.focus_tab(window, cx);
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
    fn diff_key(
        &mut self,
        workspace: &str,
        key: &Key,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) -> bool {
        let Some(pane) = self.diffs.get(workspace) else {
            return false;
        };
        let used = pane.key(key) == KeyOutcome::Consumed;
        let effects = pane.take_effects();
        for effect in effects {
            self.run_effect(workspace, effect, window, cx);
        }
        used
    }

    /// Do what a key of the diff pane of `workspace` asked of the shell.
    fn run_effect(
        &mut self,
        workspace: &str,
        effect: Effect,
        window: &mut Window,
        cx: &mut Context<'_, Self>,
    ) {
        match effect {
            Effect::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Effect::Patch { action, patch } => {
                self.diff_error = self.diffs.apply(workspace, action, &patch).err();
            }
            Effect::Open { file, line } => {
                let path = self.diffs.path_of(workspace, file);
                if let Some(path) = path {
                    self.open_editor_at(workspace, (&path, u32::try_from(line).ok()), window, cx);
                }
            }
            Effect::Follow => self.set_follow(workspace, cx),
            Effect::None => {}
        }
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
                self.diffs.install(workspace, loaded)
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
                let folder = this.update(cx, |shell, _| shell.diffs.folder(&name)).ok();
                let loaded = load_task(folder, cx).await;
                alive = show_loaded(&this, &name, loaded, cx);
            }
        });
        self.follows.insert(workspace.to_owned(), task);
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

    /// Opens the top pane for the workspace the list just focused, unless it is already the one shown.
    fn sync_top(&mut self, cx: &Context<'_, Self>) {
        let Some(ws) = self.controller.workspaces().focused().map(str::to_owned) else {
            return;
        };
        if self.top.as_ref().is_some_and(|top| top.host.ws() == ws) {
            return;
        }
        let link = worker::start(&ws, self.settings.clone());
        let host = TopHost::new(&ws, link.as_ref().map(|link| link.commands.clone()));
        let listen = link.as_ref().map(|link| listen(link.events.clone(), cx));
        self.top = Some(TopState {
            host,
            scroll: ScrollHandle::new(),
            shown: None,
            _link: link,
            _listen: listen,
        });
        self.focus_top(false);
    }

    fn focus_top(&mut self, focused: bool) {
        self.top_focused = focused;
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

    /// A read or note from the pane's threads: redraw only when it changed something.
    fn on_event(&mut self, event: Event, cx: &mut Context<'_, Self>) {
        if self.top.as_mut().is_some_and(|top| top.host.apply(event)) {
            cx.notify();
        }
    }

    /// Whether the top pane used `key`: the pane's keys go to it while it has the keyboard.
    fn route_to_top(&mut self, key: &Key) -> bool {
        self.top_focused
            && self.controller.palette().is_none()
            && self
                .top
                .as_mut()
                .is_some_and(|top| top.host.key(key) == KeyOutcome::Consumed)
    }

    /// A palette choice of a button goes to the pane that is open; with none it is only logged.
    fn press_button(&mut self, button: &str) {
        if let Some(top) = self.top.as_mut() {
            top.host.press(button);
        } else {
            writeln!(std::io::stderr(), "ob-gui: press {button}").unwrap_or_default();
        }
    }

    /// The pane of the focused tab, or a line saying why there is none.
    fn pane_area(&mut self) -> Option<gpui::AnyElement> {
        let workspace = self.controller.workspaces().focused()?.to_owned();
        if let Some(message) = &self.diff_error {
            return Some(
                div()
                    .p(px(PALETTE_PAD))
                    .text_color(rgb(self.theme.color(Token::Danger).hex()))
                    .child(format!("{workspace}: {message}"))
                    .into_any_element(),
            );
        }
        if self.diff_open.contains(&workspace)
            && let Some(pane) = self.diffs.get(&workspace)
        {
            return Some(pane.view());
        }
        let id = self
            .editors
            .get(&workspace)
            .and_then(|stack| stack.last())
            .cloned()
            .unwrap_or_else(|| session_id(&workspace, self.kind_of(&workspace)));
        Some(match self.terminals.view(&id) {
            Ok(view) => view,
            Err(message) => div()
                .p(px(PALETTE_PAD))
                .text_color(rgb(self.theme.color(Token::Danger).hex()))
                .child(format!("{workspace}: {message}"))
                .into_any_element(),
        })
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<'_, Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        let keystroke = &event.keystroke;
        let modifiers = [
            (keystroke.modifiers.control, Modifiers::CTRL),
            (keystroke.modifiers.shift, Modifiers::SHIFT),
            (keystroke.modifiers.alt, Modifiers::ALT),
        ]
        .into_iter()
        .filter(|(held, _)| *held)
        .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier));
        let key = Key {
            name: keystroke.key.clone(),
            modifiers,
        };
        if self.route_to_top(&key) {
            cx.notify();
            return;
        }
        if let Some(workspace) = self.diff_workspace()
            && self.diff_key(&workspace, &key, window, cx)
        {
            cx.notify();
            return;
        }
        match self.controller.press(&key, keystroke.key_char.as_deref()) {
            Outcome::Idle => {}
            Outcome::Quit => cx.quit(),
            Outcome::Press(button) => self.press_button(&button),
        }
        self.sync_top(cx);
        if self.controller.workspaces().focused().is_some()
            && !self.top_focused
            && self.diff_workspace().is_none()
        {
            self.focus_tab(window, cx);
        }
        cx.notify();
    }

    fn palette_view(&self, palette: &Palette) -> impl IntoElement {
        let colour = |token: Token| rgb(self.theme.color(token).hex());
        let rows: Vec<_> = palette
            .matches()
            .take(PALETTE_ROWS)
            .enumerate()
            .map(|(index, command)| {
                let background = if index == palette.highlighted() {
                    Token::Selection
                } else {
                    Token::Panel
                };
                div()
                    .px(px(PALETTE_PAD))
                    .bg(colour(background))
                    .child(command.title.clone())
            })
            .collect();
        div()
            .absolute()
            .top(px(PALETTE_TOP))
            .left(px(PALETTE_PAD))
            .w(px(PALETTE_WIDTH))
            .flex()
            .flex_col()
            .border_1()
            .border_color(colour(Token::Border))
            .bg(colour(Token::Panel))
            .child(
                div()
                    .px(px(PALETTE_PAD))
                    .text_color(colour(Token::Accent))
                    .child(format!("> {}", palette.query())),
            )
            .children(rows)
    }
}

/// Alt-Escape takes the keyboard back from a terminal pane to the workspace list.
fn is_leave(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "escape"
}

/// Alt-T hands the keyboard to the top pane and back.
fn is_toggle_top(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "t"
}

/// Alt-D shows or hides the diff of the tab.
fn is_toggle_diff(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "d"
}

/// Alt-S switches the tab between the agent and the shell.
fn is_toggle_shell(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "s"
}

/// Alt-E opens the editor on the file named by `OB_GUI_EDIT`.
fn is_open_editor(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.key == "e"
}

/// Ctrl-Alt-C types the command that resumes the agent's session in the real `claude` TUI into the shell.
fn is_resume(event: &KeyDownEvent) -> bool {
    event.keystroke.modifiers.alt && event.keystroke.modifiers.control && event.keystroke.key == "c"
}

/// Alt-] and Alt-[ move to the next and the previous tab.
fn tab_step(event: &KeyDownEvent) -> Option<bool> {
    let keystroke = &event.keystroke;
    match (keystroke.modifiers.alt, keystroke.key.as_str()) {
        (true, "]") => Some(true),
        (true, "[") => Some(false),
        _ => None,
    }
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
        if !self.reported {
            self.reported = true;
            let started = self.started;
            let options = self.options;
            window.on_next_frame(move |_, cx| on_first_frame(options, started, cx));
            window.focus(&self.focus, cx);
        }
        self.close_finished_editor(window, cx);
        if let Some(workspace) = self.diff_workspace()
            && let Some(pane) = self.diffs.get(&workspace)
        {
            pane.resized(Size {
                width: u32::from(window.viewport_size().width),
                height: u32::from(window.viewport_size().height),
            });
        }
        let pane = self.pane_area();
        let prepared = self.top.as_mut().map(TopState::prepare);
        let top = prepared
            .as_ref()
            .map(|(view, note, scroll)| top_view::top(view, note.as_deref(), scroll, &self.theme));
        let edge = if self.top_focused {
            Token::Accent
        } else {
            Token::Border
        };
        let palette = self
            .controller
            .palette()
            .map(|palette| self.palette_view(palette));
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if is_leave(event) {
                    this.focus_top(false);
                    window.focus(&this.focus, cx);
                } else if is_toggle_top(event) {
                    this.toggle_top(window, cx);
                } else if is_toggle_diff(event) {
                    this.toggle_diff(window, cx);
                } else if is_toggle_shell(event) {
                    this.toggle_shell();
                    this.focus_tab(window, cx);
                } else if is_open_editor(event) {
                    this.open_editor(window, cx);
                } else if is_resume(event) {
                    this.resume_in_shell(window, cx);
                } else if let Some(forward) = tab_step(event) {
                    this.controller.cycle_tab(forward);
                    this.focus_tab(window, cx);
                } else {
                    return;
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key(event, window, cx);
            }))
            .bg(rgb(self.theme.color(Token::Background).hex()))
            .text_color(rgb(self.theme.color(Token::Foreground).hex()))
            .child(
                div()
                    .w(px(LIST_WIDTH))
                    .h_full()
                    .flex_none()
                    .child(workspace_list::list(
                        self.controller.workspaces(),
                        &self.theme,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .flex()
                    .flex_col()
                    .children(top.map(|element| {
                        div()
                            .h(px(TOP_HEIGHT))
                            .flex_none()
                            .overflow_hidden()
                            .border_b_1()
                            .border_color(rgb(self.theme.color(edge).hex()))
                            .child(element)
                    }))
                    .children(pane.map(|pane| div().flex_1().w_full().child(pane))),
            )
            .children(palette)
    }
}
