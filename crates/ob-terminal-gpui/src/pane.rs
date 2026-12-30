//! A host session read on its own thread, shown by a [`TerminalView`].

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use async_channel::Sender;
use gpui::{
    AnyElement, App, AppContext as _, AsyncApp, ClipboardItem, Entity, FocusHandle,
    IntoElement as _, WeakEntity,
};
use ob_gui_api::{Pane, Size};
use ob_terminal::{
    ClientConfig, ExitInfo, InputModes, Notice, PtydClient, Screen, ScreenConfig, ScrollBy,
    Session, SessionError, Snapshot, SpawnRequest, encode_focus, encode_paste,
};

use crate::palette::Palette;
use crate::route::{Action, Command, route};
use crate::view::{TerminalConfig, TerminalEvent, TerminalView};

/// FNV-1a: stable across runs and toolchains, so a session id stays the same.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKind {
    Shell,
    Claude,
    /// Opened on a file from the diff view.
    Editor,
}

impl PaneKind {
    const fn label(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Claude => "claude",
            Self::Editor => "editor",
        }
    }
}

/// Stable, so a restarted GUI reattaches. The agent is the `agent-<ws>` session (`ob_pty::agent_id`) the tmux pane
/// attaches to as well.
#[must_use]
pub fn session_id(workspace: &str, kind: PaneKind) -> String {
    match kind {
        PaneKind::Claude => format!("agent-{workspace}"),
        PaneKind::Shell | PaneKind::Editor => format!("gui-{workspace}-{}", kind.label()),
    }
}

/// One session per file: opening a file again returns to its running editor.
#[must_use]
pub fn editor_session_id(workspace: &str, file: &Path) -> String {
    let hash = file
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(FNV_OFFSET, |hash, byte| {
            (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
        });
    format!("gui-{workspace}-editor-{hash:016x}")
}

#[must_use]
pub fn shell_request(shell: &str, cwd: PathBuf, columns: u16, rows: u16) -> SpawnRequest {
    SpawnRequest {
        argv: vec![shell.to_owned()],
        env: [
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
        ]
        .into(),
        cwd,
        columns,
        rows,
    }
}

#[derive(Debug, Clone)]
pub struct PaneConfig {
    pub view: TerminalConfig,
    pub screen: ScreenConfig,
    pub client: ClientConfig,
    /// The longest a scroll or selection waits to be applied; keys have their own writer thread.
    pub poll_interval: Duration,
    /// The same while hidden: the socket is still drained, less often, and no frame reaches the window.
    pub hidden_poll_interval: Duration,
    /// In bytes; a longer OSC 52 clipboard write is dropped.
    pub clipboard_limit: usize,
}

impl Default for PaneConfig {
    fn default() -> Self {
        Self {
            view: TerminalConfig::default(),
            screen: ScreenConfig::default(),
            client: ClientConfig::default(),
            poll_interval: Duration::from_millis(16),
            hidden_poll_interval: Duration::from_millis(100),
            clipboard_limit: 1 << 20,
        }
    }
}

enum Update {
    /// The selection, asked for by a release or a key.
    Copied(String),
    Frame {
        snapshot: Snapshot,
        modes: InputModes,
    },
    Notice(Notice),
    Exited(ExitInfo),
    Failed(String),
}

fn apply(session: &mut Session, command: Command) -> Result<(), SessionError> {
    match command {
        Command::Resize { columns, rows } => session.resize(columns, rows)?,
        Command::Begin { kind, cell, side } => {
            session.screen_mut().begin_selection(kind, cell, side);
        }
        Command::Extend { cell, side } => session.screen_mut().update_selection(cell, side),
        Command::Scroll(by) => session.screen_mut().scroll(by),
        Command::Deselect => session.screen_mut().clear_selection(),
        // answered by the reader, which holds the way back to the UI
        Command::Copy => {}
    }
    Ok(())
}

fn copyable(screen: &Screen) -> Option<String> {
    screen.selected_text().filter(|text| !text.is_empty())
}

fn frame(screen: &Screen) -> Update {
    Update::Frame {
        snapshot: screen.snapshot(),
        modes: screen.input_modes(),
    }
}

/// False once the pane is gone.
fn deliver(updates: &Sender<Update>, update: Update) -> bool {
    updates.send_blocking(update).is_ok()
}

/// False when the thread should end.
fn round(
    session: &mut Session,
    jobs: &mpsc::Receiver<Command>,
    updates: &Sender<Update>,
    (interval, visible): (Duration, bool),
    dirty: &mut bool,
) -> bool {
    let pumped = match session.pump(interval) {
        Ok(pumped) => pumped,
        Err(err) => {
            deliver(updates, Update::Failed(err.to_string()));
            return false;
        }
    };
    let mut changed = pumped.changed;
    for notice in pumped.notices {
        if !deliver(updates, Update::Notice(notice)) {
            return false;
        }
    }
    if let Some(exit) = pumped.exit {
        if deliver(updates, frame(session.screen())) {
            deliver(updates, Update::Exited(exit));
        }
        return false;
    }
    loop {
        let job = match jobs.try_recv() {
            Ok(job) => job,
            Err(mpsc::TryRecvError::Empty) => break,
            Err(mpsc::TryRecvError::Disconnected) => return false,
        };
        // a plain click selects nothing, and must not overwrite the clipboard
        if job == Command::Copy {
            if copyable(session.screen())
                .is_some_and(|text| !deliver(updates, Update::Copied(text)))
            {
                return false;
            }
            continue;
        }
        if let Err(err) = apply(session, job) {
            deliver(updates, Update::Failed(err.to_string()));
            return false;
        }
        changed = true;
    }
    *dirty |= changed;
    // a hidden pane keeps its screen current but sends nothing, so the window never wakes; the newest screen goes
    // out once it is shown
    if !*dirty || !visible {
        return true;
    }
    // never wait for the UI: the daemon drops a client that reads too slowly. The next round sends the newer screen.
    match updates.try_send(frame(session.screen())) {
        Ok(()) => {
            *dirty = false;
            true
        }
        Err(async_channel::TrySendError::Full(_)) => true,
        Err(async_channel::TrySendError::Closed(_)) => false,
    }
}

/// Ends with the session or when the pane is dropped.
fn read_loop(
    mut session: Session,
    jobs: &mpsc::Receiver<Command>,
    updates: &Sender<Update>,
    waits: &Waits,
) {
    let mut dirty = false;
    loop {
        let visible = waits.visible.load(Ordering::Relaxed);
        let interval = if visible { waits.shown } else { waits.hidden };
        if !round(&mut session, jobs, updates, (interval, visible), &mut dirty) {
            return;
        }
    }
}

struct Waits {
    visible: Arc<AtomicBool>,
    shown: Duration,
    hidden: Duration,
}

/// Keys never wait for the reader, nor the UI for the socket. A refused write (program exited, slow socket)
/// loses only that input; the reader reports the exit.
fn write_loop(client: &PtydClient, id: &str, bytes: &mpsc::Receiver<Vec<u8>>) {
    for chunk in bytes {
        client.input(id, &chunk).unwrap_or_default();
    }
}

/// UI thread only.
#[derive(Clone)]
struct Shared {
    default_title: Rc<str>,
    title: Rc<RefCell<String>>,
    modes: Rc<Cell<InputModes>>,
    status: Rc<RefCell<Option<String>>>,
    exited: Rc<Cell<bool>>,
    /// None until the view is first painted.
    grid: Rc<Cell<Option<(u16, u16)>>>,
}

fn handle_notice(notice: Notice, ui: &Ui, cx: &AsyncApp) {
    match notice {
        Notice::Title(title) => *ui.shared.title.borrow_mut() = title,
        Notice::ResetTitle => *ui.shared.title.borrow_mut() = ui.shared.default_title.to_string(),
        Notice::Clipboard { text, .. } if text.len() <= ui.clipboard_limit => {
            let hint = !text.is_empty();
            cx.update(|app| app.write_to_clipboard(ClipboardItem::new_string(text)));
            if hint {
                show_copied(ui, cx);
            }
        }
        Notice::ColorRequest(query) => {
            let [_, red, green, blue] = ui.palette.resolve_index(query.index()).to_be_bytes();
            ui.writer
                .send(query.reply(red, green, blue))
                .unwrap_or_default();
        }
        Notice::Clipboard { .. } | Notice::Bell | Notice::Reply(_) => {}
    }
}

fn show_copied(ui: &Ui, cx: &AsyncApp) {
    // the pane may be gone by now
    cx.update(|app| ui.view.update(app, TerminalView::copied))
        .unwrap_or_default();
}

/// Both, so either paste gesture gets it.
fn copy_selection(text: String, cx: &App) {
    let item = ClipboardItem::new_string(text);
    #[cfg(any(target_os = "linux", target_os = "freebsd"))]
    cx.write_to_primary(item.clone());
    cx.write_to_clipboard(item);
}

struct Ui {
    clipboard_limit: usize,
    view: WeakEntity<TerminalView>,
    shared: Shared,
    palette: Palette,
    writer: mpsc::Sender<Vec<u8>>,
}

/// False when the loop should end.
fn on_update(update: Update, ui: &Ui, cx: &mut AsyncApp) -> bool {
    match update {
        Update::Copied(text) => {
            cx.update(|app| copy_selection(text, app));
            show_copied(ui, cx);
            true
        }
        Update::Frame { snapshot, modes } => {
            ui.shared.modes.set(modes);
            ui.view
                .update(cx, |view, cx| view.set_snapshot(snapshot, cx))
                .is_ok()
        }
        Update::Notice(notice) => {
            handle_notice(notice, ui, cx);
            true
        }
        Update::Exited(exit) => {
            let how = exit
                .code
                .map_or_else(|| "by signal".to_owned(), |code| code.to_string());
            *ui.shared.status.borrow_mut() = Some(format!("exited {how}"));
            ui.shared.exited.set(true);
            true
        }
        Update::Failed(message) => {
            *ui.shared.status.borrow_mut() = Some(message);
            false
        }
    }
}

fn note_grid(grid: &Cell<Option<(u16, u16)>>, event: &TerminalEvent) {
    if let TerminalEvent::Resize { columns, rows } = event {
        grid.set(Some((*columns, *rows)));
    }
}

fn dispatch(
    event: &TerminalEvent,
    modes: InputModes,
    writer: &mpsc::Sender<Vec<u8>>,
    jobs: &mpsc::Sender<Command>,
) {
    for action in route(event, modes) {
        match action {
            Action::Write(bytes) => writer.send(bytes).unwrap_or_default(),
            Action::Command(command) => jobs.send(command).unwrap_or_default(),
        }
    }
}

pub struct TerminalPane {
    view: Entity<TerminalView>,
    shared: Shared,
    kind: PaneKind,
    writer: mpsc::Sender<Vec<u8>>,
    jobs: mpsc::Sender<Command>,
    visible: Arc<AtomicBool>,
}

impl std::fmt::Debug for TerminalPane {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TerminalPane")
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

impl TerminalPane {
    /// Attaches to `id` (see [`session_id`] and [`editor_session_id`]), starting it from `request` when not running.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached or refuses.
    pub fn open(
        client: PtydClient,
        (id, kind): (&str, PaneKind),
        request: &SpawnRequest,
        config: PaneConfig,
        cx: &mut App,
    ) -> Result<Self, SessionError> {
        let session = Session::open(client.clone(), id, request, config.screen)?;

        Ok(Self::mount(client, session, (id, kind), config, cx))
    }

    /// Never starts it: the daemon owns the program.
    ///
    /// # Errors
    /// [`SessionError`] when the daemon cannot be reached, refuses, or runs no session `id`.
    pub fn attach(
        client: PtydClient,
        (id, kind): (&str, PaneKind),
        size: (u16, u16),
        config: PaneConfig,
        cx: &mut App,
    ) -> Result<Self, SessionError> {
        let session = Session::attach(client.clone(), id, size, config.screen)?;

        Ok(Self::mount(client, session, (id, kind), config, cx))
    }

    fn mount(
        client: PtydClient,
        session: Session,
        (id, kind): (&str, PaneKind),
        config: PaneConfig,
        cx: &mut App,
    ) -> Self {
        let id = id.to_owned();
        let (update_sender, update_receiver) = async_channel::bounded(4);
        let (job_sender, job_receiver) = mpsc::channel();
        let (writer, write_receiver) = mpsc::channel();
        let shared = Shared {
            default_title: Rc::from(kind.label()),
            title: Rc::new(RefCell::new(kind.label().to_owned())),
            modes: Rc::new(Cell::new(InputModes::DEFAULT)),
            status: Rc::new(RefCell::new(None)),
            exited: Rc::new(Cell::new(false)),
            grid: Rc::new(Cell::new(None)),
        };
        let sink_shared = shared.clone();
        let sink_writer = writer.clone();
        let sink_jobs = job_sender.clone();
        let palette = config.view.palette;
        let view = cx.new(|cx| {
            TerminalView::new(cx, config.view, move |event: TerminalEvent| {
                note_grid(&sink_shared.grid, &event);
                dispatch(&event, sink_shared.modes.get(), &sink_writer, &sink_jobs);
            })
        });
        let visible = Arc::new(AtomicBool::new(true));
        let waits = Waits {
            visible: Arc::clone(&visible),
            shown: config.poll_interval,
            hidden: config.hidden_poll_interval,
        };
        thread::spawn(move || read_loop(session, &job_receiver, &update_sender, &waits));
        thread::spawn(move || write_loop(&client, &id, &write_receiver));
        let ui = Ui {
            clipboard_limit: config.clipboard_limit,
            view: view.downgrade(),
            shared: shared.clone(),
            palette,
            writer: writer.clone(),
        };
        cx.spawn(async move |cx| {
            while let Ok(update) = update_receiver.recv().await
                && on_update(update, &ui, cx)
            {}
        })
        .detach();
        Self {
            view,
            shared,
            kind,
            writer,
            jobs: job_sender,
            visible,
        }
    }

    #[must_use]
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle().clone()
    }

    /// Columns and rows as last painted.
    #[must_use]
    pub fn grid(&self) -> Option<(u16, u16)> {
        self.shared.grid.get()
    }

    /// The rows drawn, as plain text.
    #[must_use]
    pub fn text(&self, cx: &App) -> Vec<String> {
        self.view.read(cx).text()
    }

    /// A hidden pane draws nothing and does not wake the window.
    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Relaxed)
    }

    /// Bracketed when the program asked for it.
    pub fn paste(&self, text: &str) {
        let bytes = encode_paste(text, self.shared.modes.get());
        self.writer.send(bytes).unwrap_or_default();
    }

    pub fn type_keys(&self, keys: &str) {
        self.writer
            .send(keys.as_bytes().to_vec())
            .unwrap_or_default();
    }

    pub fn scroll(&self, by: ScrollBy) {
        self.jobs.send(Command::Scroll(by)).unwrap_or_default();
    }

    /// The shell then closes an editor pane and refreshes the view it was opened from.
    #[must_use]
    pub fn has_exited(&self) -> bool {
        self.shared.exited.get()
    }

    /// An exit or a broken connection.
    #[must_use]
    pub fn status(&self) -> Option<String> {
        self.shared.status.borrow().clone()
    }
}

impl Pane<AnyElement> for TerminalPane {
    fn title(&self) -> String {
        self.shared.title.borrow().clone()
    }

    fn focus_changed(&mut self, focused: bool) {
        if let Some(bytes) = encode_focus(focused, self.shared.modes.get()) {
            self.writer.send(bytes).unwrap_or_default();
        }
    }

    fn resized(&mut self, _size: Size) {}

    fn view(&mut self) -> AnyElement {
        self.view.clone().into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use ob_terminal::{CellPoint, CellSide, ClipboardTarget, SelectionKind};
    use pretty_assertions::assert_eq;

    use super::*;

    #[gpui::test]
    fn a_selection_and_a_program_write_reach_the_clipboard_and_show_the_hint(
        cx: &gpui::TestAppContext,
    ) {
        let mut app = cx.to_async();
        let view = app
            .update(|app| app.new(|cx| TerminalView::new(cx, TerminalConfig::default(), |_| {})));
        let ui = Ui {
            clipboard_limit: 16,
            view: view.downgrade(),
            shared: Shared {
                default_title: Rc::from("shell"),
                title: Rc::default(),
                modes: Rc::new(Cell::new(InputModes::DEFAULT)),
                status: Rc::default(),
                exited: Rc::default(),
                grid: Rc::default(),
            },
            palette: Palette::default(),
            writer: mpsc::channel().0,
        };
        let shown = |cx: &gpui::TestAppContext| view.read_with(cx, |view, _| view.hint_shown());
        let clipboard =
            |cx: &gpui::TestAppContext| cx.read_from_clipboard().and_then(|item| item.text());

        on_update(Update::Copied("picked".to_owned()), &ui, &mut app);
        assert_eq!(
            (clipboard(cx), shown(cx)),
            (Some("picked".to_owned()), true)
        );
        #[cfg(any(target_os = "linux", target_os = "freebsd"))]
        assert_eq!(
            app.update(|app| app.read_from_primary().and_then(|item| item.text())),
            Some("picked".to_owned())
        );

        cx.executor().advance_clock(Duration::from_secs(2));
        cx.executor().run_until_parked();
        let write = Notice::Clipboard {
            target: ClipboardTarget::Clipboard,
            text: "osc".to_owned(),
        };
        handle_notice(write, &ui, &app);
        assert_eq!((clipboard(cx), shown(cx)), (Some("osc".to_owned()), true));
    }

    #[test]
    fn a_click_selects_nothing_to_copy() {
        let mut screen = Screen::new(20, 2, ScreenConfig::default());
        screen.feed(b"hello");
        screen.begin_selection(
            SelectionKind::Simple,
            CellPoint { row: 0, column: 1 },
            CellSide::Left,
        );
        assert_eq!(copyable(&screen), None);

        screen.update_selection(CellPoint { row: 0, column: 3 }, CellSide::Right);
        assert_eq!(copyable(&screen), Some("ell".to_owned()));
    }

    #[test]
    fn a_pane_has_a_stable_session_id_per_workspace_and_kind() {
        assert_eq!(session_id("gui-x", PaneKind::Claude), "agent-gui-x");
        assert_eq!(session_id("w1", PaneKind::Shell), "gui-w1-shell");
        assert_eq!(
            editor_session_id("w1", Path::new("src/main.rs")),
            editor_session_id("w1", Path::new("src/main.rs"))
        );
        assert_eq!(
            editor_session_id("w1", Path::new("a")),
            "gui-w1-editor-af63dc4c8601ec8c"
        );
        assert_ne!(
            editor_session_id("w1", Path::new("a")),
            editor_session_id("w1", Path::new("b"))
        );
    }

    #[test]
    fn the_shell_starts_with_a_terminal_type_in_its_directory() {
        let request = shell_request("/bin/zsh", PathBuf::from("/work"), 80, 24);
        assert_eq!(
            (
                request.argv,
                request.env.get("TERM").cloned(),
                request.env.get("COLORTERM").cloned(),
                request.cwd,
                request.columns,
                request.rows
            ),
            (
                vec!["/bin/zsh".to_owned()],
                Some("xterm-256color".to_owned()),
                Some("truecolor".to_owned()),
                PathBuf::from("/work"),
                80,
                24
            )
        );
    }
}
