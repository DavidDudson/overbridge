//! A terminal pane: a `ptyd` session read on its own thread, shown by a [`TerminalView`].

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

/// FNV-1a: a hash that does not change between runs or toolchains, so a session id stays the same.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Which program a pane hosts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaneKind {
    /// The user's shell.
    Shell,
    /// The workspace's agent (the real claude TUI).
    Claude,
    /// The editor opened on a file from the diff view.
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

/// The host's session id of a workspace's pane, so a restarted GUI attaches to the program it left running.
///
/// The agent is the workspace's own `agent-<ws>` session (`ob_pty::agent_id`), the one the tmux pane attaches to as well.
#[must_use]
pub fn session_id(workspace: &str, kind: PaneKind) -> String {
    match kind {
        PaneKind::Claude => format!("agent-{workspace}"),
        PaneKind::Shell | PaneKind::Editor => format!("gui-{workspace}-{}", kind.label()),
    }
}

/// The `ptyd` session id of an editor on `file`: one session per file, so opening another file starts another editor
/// and opening the same file again returns to the one still running.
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

/// The request that starts the user's shell in `cwd`.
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

/// Tunables of a pane. Every field has a default.
#[derive(Debug, Clone)]
pub struct PaneConfig {
    /// How the view looks.
    pub view: TerminalConfig,
    /// The screen's emulator settings.
    pub screen: ScreenConfig,
    /// The daemon connection's settings.
    pub client: ClientConfig,
    /// How long the reader thread waits for output before it looks for commands: the longest a scroll or a
    /// selection waits to be applied. Keys are written by their own thread and never wait for it.
    pub poll_interval: Duration,
    /// The same wait while the pane is hidden: the reader still drains the socket, but wakes less often, and no frame
    /// reaches the window until the pane is shown again.
    pub hidden_poll_interval: Duration,
    /// The most bytes of a program's clipboard write (OSC 52) that reach the system clipboard; a longer one is dropped.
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

/// What the reader thread tells the UI.
enum Update {
    Frame {
        snapshot: Snapshot,
        modes: InputModes,
    },
    Notice(Notice),
    Exited(ExitInfo),
    Failed(String),
}

/// What the UI asks of the reader thread.
enum Job {
    Do(Command),
    Copy(mpsc::Sender<Option<String>>),
}

fn apply(session: &mut Session, job: Job) -> Result<bool, SessionError> {
    match job {
        Job::Do(command) => {
            match command {
                Command::Resize { columns, rows } => session.resize(columns, rows)?,
                Command::Begin { kind, cell, side } => {
                    session.screen_mut().begin_selection(kind, cell, side);
                }
                Command::Extend { cell, side } => session.screen_mut().update_selection(cell, side),
                Command::Scroll(by) => session.screen_mut().scroll(by),
                Command::Deselect => session.screen_mut().clear_selection(),
            }
            Ok(true)
        }
        Job::Copy(reply) => {
            reply
                .send(session.screen().selected_text())
                .unwrap_or_default();
            Ok(false)
        }
    }
}

fn frame(screen: &Screen) -> Update {
    Update::Frame {
        snapshot: screen.snapshot(),
        modes: screen.input_modes(),
    }
}

/// Sends to the UI; false once the pane is gone.
fn deliver(updates: &Sender<Update>, update: Update) -> bool {
    updates.send_blocking(update).is_ok()
}

/// One round of the reader: the daemon's output, then the UI's jobs. False when the thread should end.
fn round(
    session: &mut Session,
    jobs: &mpsc::Receiver<Job>,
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
        match apply(session, job) {
            Ok(touched) => changed |= touched,
            Err(err) => {
                deliver(updates, Update::Failed(err.to_string()));
                return false;
            }
        }
    }
    *dirty |= changed;
    // A hidden pane keeps its screen current and sends nothing: the window neither redraws nor wakes for it, and the
    // newest screen goes out in the first round after it is shown.
    if !*dirty || !visible {
        return true;
    }
    // A frame the UI has not taken yet is not waited for: the reader keeps draining the socket, or the daemon
    // drops a client that reads too slowly. The next round sends the newer screen.
    match updates.try_send(frame(session.screen())) {
        Ok(()) => {
            *dirty = false;
            true
        }
        Err(async_channel::TrySendError::Full(_)) => true,
        Err(async_channel::TrySendError::Closed(_)) => false,
    }
}

/// The reader thread: it owns the session and its screen, and ends with the session or when the pane is dropped.
fn read_loop(
    mut session: Session,
    jobs: &mpsc::Receiver<Job>,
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

/// How long the reader waits for output, by whether the pane is on screen.
struct Waits {
    visible: Arc<AtomicBool>,
    shown: Duration,
    hidden: Duration,
}

/// The writer thread: keys never wait for the reader, and the UI never waits for the socket. A write the daemon
/// refuses (the program exited, a slow socket) loses that input and nothing else; the reader reports the exit.
fn write_loop(client: &PtydClient, id: &str, bytes: &mpsc::Receiver<Vec<u8>>) {
    for chunk in bytes {
        client.input(id, &chunk).unwrap_or_default();
    }
}

/// Shared state the pane and its receive loop both touch, on the UI thread.
#[derive(Clone)]
struct Shared {
    default_title: Rc<str>,
    title: Rc<RefCell<String>>,
    modes: Rc<Cell<InputModes>>,
    status: Rc<RefCell<Option<String>>>,
    exited: Rc<Cell<bool>>,
}

fn handle_notice(notice: Notice, ui: &Ui, cx: &AsyncApp) {
    match notice {
        Notice::Title(title) => *ui.shared.title.borrow_mut() = title,
        Notice::ResetTitle => *ui.shared.title.borrow_mut() = ui.shared.default_title.to_string(),
        Notice::Clipboard { text, .. } if text.len() <= ui.clipboard_limit => {
            cx.update(|app| app.write_to_clipboard(ClipboardItem::new_string(text)));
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

/// What the receive loop on the UI thread works with.
struct Ui {
    clipboard_limit: usize,
    view: WeakEntity<TerminalView>,
    shared: Shared,
    palette: Palette,
    writer: mpsc::Sender<Vec<u8>>,
}

/// Applies one update on the UI thread. False when the loop should end.
fn on_update(update: Update, ui: &Ui, cx: &mut AsyncApp) -> bool {
    match update {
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

/// Sends what an event asks for to the writer thread or the reader thread.
fn dispatch(
    event: &TerminalEvent,
    modes: InputModes,
    writer: &mpsc::Sender<Vec<u8>>,
    jobs: &mpsc::Sender<Job>,
) {
    for action in route(event, modes) {
        match action {
            Action::Write(bytes) => writer.send(bytes).unwrap_or_default(),
            Action::Command(command) => jobs.send(Job::Do(command)).unwrap_or_default(),
        }
    }
}

/// A terminal pane on the shell's [`Pane`] trait.
pub struct TerminalPane {
    view: Entity<TerminalView>,
    shared: Shared,
    kind: PaneKind,
    writer: mpsc::Sender<Vec<u8>>,
    jobs: mpsc::Sender<Job>,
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
    /// Attaches to session `id` (see [`session_id`] and [`editor_session_id`]), starting it from `request` when it
    /// is not running.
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

    /// Attaches to the running session `id` and never starts it: the daemon owns the program.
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
        };
        let sink_shared = shared.clone();
        let sink_writer = writer.clone();
        let sink_jobs = job_sender.clone();
        let palette = config.view.palette;
        let view = cx.new(|cx| {
            TerminalView::new(cx, config.view, move |event: TerminalEvent| {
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

    /// The view's focus handle, for the shell to focus the pane.
    #[must_use]
    pub fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.view.read(cx).focus_handle().clone()
    }

    /// Tells the pane whether it is on screen. A hidden pane draws nothing and does not wake the window.
    pub fn set_visible(&self, visible: bool) {
        self.visible.store(visible, Ordering::Relaxed);
    }

    /// Pastes text, bracketed when the program asked for it.
    pub fn paste(&self, text: &str) {
        let bytes = encode_paste(text, self.shared.modes.get());
        self.writer.send(bytes).unwrap_or_default();
    }

    /// The selected text, if any.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let (reply, answer) = mpsc::channel();
        self.jobs.send(Job::Copy(reply)).ok()?;
        answer
            .recv_timeout(Duration::from_millis(200))
            .ok()
            .flatten()
    }

    /// Scrolls the history.
    pub fn scroll(&self, by: ScrollBy) {
        self.jobs
            .send(Job::Do(Command::Scroll(by)))
            .unwrap_or_default();
    }

    /// Whether the program ended. The shell closes an editor pane then and refreshes the view it was opened from.
    #[must_use]
    pub fn has_exited(&self) -> bool {
        self.shared.exited.get()
    }

    /// Why the pane ended, once it has: an exit or a broken connection.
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
    use pretty_assertions::assert_eq;

    use super::*;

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
