//! One session on obd's PTY host per opened workspace, started on first use.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use gpui::{AnyElement, App, FocusHandle};
use ob_env::editors::TerminalEditor;
use ob_gui_api::metrics::text;
use ob_gui_api::{Pane as _, Theme};
use ob_gui_views::{GuiViewsSection, std_duration};
use ob_terminal::{ClientConfig, PtydClient, SpawnRequest, editor_argv, editor_request};
use ob_terminal_gpui::{
    Palette, PaneConfig, PaneKind, TerminalPane, editor_session_id, session_id,
};

use crate::agent_attach;
use crate::daemon::Daemon;
use crate::recent::Recent;

pub(crate) const ORCHESTRATOR: &str = "@root";

const COLUMNS: u16 = 80;
const ROWS: u16 = 24;

enum Slot {
    Live(Box<TerminalPane>),
    Failed(String),
}

/// `OVERBRIDGE_ROOT`, else `~/workspaces`.
pub(crate) fn root_from(lookup: impl Fn(&str) -> Option<String>) -> PathBuf {
    ob_fs::resolve_root(
        lookup("OVERBRIDGE_ROOT").as_deref().map(OsStr::new),
        Path::new(&lookup("HOME").unwrap_or_default()),
    )
}

fn socket(root: &Path) -> PathBuf {
    root.join(".overbridge").join("session.sock")
}

/// None for an id with anything but letters, digits, `-` and `_`, which a shell must never see.
fn resume_command(ws: &str, session: &str) -> Option<String> {
    let plain = !session.is_empty()
        && session
            .chars()
            .all(|letter| letter.is_ascii_alphanumeric() || letter == '-' || letter == '_');
    plain.then(|| format!("ob agent-exec {ws} -- claude --resume {session}"))
}

/// From the workspace's `origin.json`; none when the file names no session or a bad one.
fn resume_line(ws: &str, origin: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(origin).ok()?;

    resume_command(ws, value.get("session")?.as_str()?)
}

fn argv(kind: PaneKind) -> Vec<String> {
    match kind {
        PaneKind::Claude | PaneKind::Editor => vec!["claude".to_owned()],
        PaneKind::Shell => vec![std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_owned())],
    }
}

/// A suffix that is not a number belongs to the file name.
pub(crate) fn split_target(text: &str) -> (PathBuf, Option<u32>) {
    text.rsplit_once(':')
        .and_then(|(file, line)| Some((file, line.parse().ok()?)))
        .map_or_else(
            || (PathBuf::from(text), None),
            |(file, line)| (PathBuf::from(file), Some(line)),
        )
}

/// `config.yml` alone can set `editor`: it is a command to run.
fn editor_command(root: &Path) -> Option<String> {
    let path = std::env::var("PATH").unwrap_or_default();
    let config = ob_config::load_root_raw(&root.join(ob_config::ROOT_CONFIG_FILE))
        .inspect_err(|error| log::warn!("editor: {error}"))
        .ok();
    let env = |key: &str| std::env::var(key).ok();
    let (visual, editor) = (env("VISUAL"), env("EDITOR"));

    TerminalEditor {
        config: config
            .as_ref()
            .and_then(|config| config.get("editor")?.as_str()),
        visual: visual.as_deref(),
        editor: editor.as_deref(),
        helix: ob_spawn::find_program("hx", &path).is_some(),
    }
    .command(ob_channel::next_major())
    .map(str::to_owned)
}

pub(crate) fn editor_ready(root: &Path) -> Result<(), String> {
    editor_argv(editor_command(root).as_deref(), Path::new("."), None)
        .map(drop)
        .map_err(|error| error.to_string())
}

/// `cwd` is the workspace folder.
fn request(kind: PaneKind, cwd: PathBuf, (columns, rows): (u16, u16)) -> SpawnRequest {
    SpawnRequest {
        argv: argv(kind),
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

pub(crate) struct Terminals {
    client: PtydClient,
    root: PathBuf,
    slots: BTreeMap<String, Slot>,
    /// None while agent panes start their own `claude`.
    agents: Option<Daemon>,
    /// The agent's own id, as the server last said.
    resumes: BTreeMap<String, String>,
    /// For panes opened from now on.
    theme: Theme,
    /// Likewise.
    cursor_blink: bool,
    /// The workspace and kind of each slot.
    owners: BTreeMap<String, (String, PaneKind)>,
    /// The live slots.
    recent: Recent,
    shown: Vec<String>,
    cap: usize,
    /// The grid last drawn, so a rebuilt pane reads its replay at the size it was written for.
    size: (u16, u16),
    /// Workspaces whose agent runs as a message stream, so none starts in a terminal.
    held: BTreeSet<String>,
}

impl Terminals {
    pub(crate) fn new(root: PathBuf, theme: Theme) -> Self {
        Self {
            client: PtydClient::new(socket(&root), ClientConfig::default()),
            root,
            slots: BTreeMap::new(),
            cursor_blink: true,
            agents: None,
            resumes: BTreeMap::new(),
            theme,
            owners: BTreeMap::new(),
            recent: Recent::default(),
            shown: Vec::new(),
            cap: usize::from(GuiViewsSection::default().pane_cap),
            size: (COLUMNS, ROWS),
            held: BTreeSet::new(),
        }
    }

    /// A stub window's terminals attach to the fixture's host, so they never reach a real one. Open panes are dropped,
    /// to attach again when next drawn: switching scenario ends their sessions.
    pub(crate) fn use_host(&mut self, sock: &Path) {
        self.client = PtydClient::new(sock, ClientConfig::default());
        let open: Vec<String> = self.slots.keys().cloned().collect();
        for id in open {
            self.close(&id);
        }
    }

    /// Open panes keep their colours.
    pub(crate) fn set_theme(&mut self, theme: Theme) {
        self.theme = theme;
    }

    pub(crate) fn configure(&mut self, section: &GuiViewsSection, sock: Option<&Path>) {
        self.cursor_blink = section.cursor_blink;
        self.cap = usize::from(section.pane_cap);
        if let Some(sock) = sock {
            let daemon = || Daemon::new(sock.to_path_buf(), std_duration(section.config_timeout));
            self.attach_agents(section.agent_attach.then(daemon));
        }
    }

    /// Lets the bench hold more panes live than `pane-cap`.
    pub(crate) const fn keep_up_to(&mut self, cap: usize) {
        self.cap = cap;
    }

    /// How many panes have a program running behind them.
    pub(crate) fn live(&self) -> usize {
        self.slots
            .values()
            .filter(|slot| matches!(slot, Slot::Live(pane) if pane.status().is_none()))
            .count()
    }

    fn pane_config(&self, kind: PaneKind) -> PaneConfig {
        let mut config = pane_config(kind, &self.theme);
        config.view.cursor_blink = self.cursor_blink;
        config
    }

    /// With a `daemon`, agent panes attach to the session the server owns; with none, they start their own `claude`.
    pub(crate) fn attach_agents(&mut self, daemon: Option<Daemon>) {
        self.agents = daemon;
    }

    /// Drops the agent pane of `ws` and keeps [`Self::ensure`] from opening one, until [`Self::release`].
    pub(crate) fn hold(&mut self, ws: &str) {
        self.held.insert(ws.to_owned());
        self.close(&session_id(ws, PaneKind::Claude));
    }

    pub(crate) fn release(&mut self, ws: &str) {
        self.held.remove(ws);
    }

    /// Starts a shell or editor that is not running; the agent is only attached. A failure stays as the pane's message.
    pub(crate) fn ensure(&mut self, workspace: &str, kind: PaneKind, cx: &mut App) {
        if kind == PaneKind::Claude && self.held.contains(workspace) {
            return;
        }
        let id = session_id(workspace, kind);
        if kind == PaneKind::Claude
            && (matches!(self.slots.get(&id), Some(Slot::Failed(_)))
                || self.ended(&id) && self.client.running(&id).unwrap_or(false))
        {
            self.close(&id);
        }
        self.open(workspace, kind, id.clone(), cx);
        self.keep(id, (workspace, kind));
    }

    /// An agent pane whose program exited or whose stream broke.
    fn ended(&self, id: &str) -> bool {
        matches!(self.slots.get(id), Some(Slot::Live(pane)) if pane.status().is_some())
    }

    /// None unless the workspace's agent pane ended. The check says whether a session runs for it again, and blocks on
    /// the session host, so it belongs off the window thread.
    pub(crate) fn replacement_check(
        &self,
        workspace: &str,
    ) -> Option<impl FnOnce() -> bool + Send + use<>> {
        let id = session_id(workspace, PaneKind::Claude);
        let client = self.client.clone();
        self.ended(&id)
            .then_some(move || client.running(&id).unwrap_or(false))
    }

    /// Whether a session runs for `workspace`'s agent. Blocks on the session host, so it belongs off the window thread.
    pub(crate) fn running_check(&self, workspace: &str) -> impl FnOnce() -> bool + Send + use<> {
        let id = session_id(workspace, PaneKind::Claude);
        let client = self.client.clone();
        move || client.running(&id).unwrap_or(false)
    }

    /// Drops an agent pane that ended or never attached, so its place can offer a start.
    pub(crate) fn drop_dead(&mut self, workspace: &str) {
        let id = session_id(workspace, PaneKind::Claude);
        if self.ended(&id) || matches!(self.slots.get(&id), Some(Slot::Failed(_))) {
            self.close(&id);
        }
    }

    /// Swaps an ended agent pane for its replacement, and says whether it did. Call it only once the check passed, so
    /// an agent the user quit is never started again.
    pub(crate) fn replace_agent(&mut self, workspace: &str, cx: &mut App) -> bool {
        let id = session_id(workspace, PaneKind::Claude);
        let ended = self.ended(&id);
        if ended {
            self.close(&id);
            self.ensure(workspace, PaneKind::Claude, cx);
        }
        ended
    }

    fn open(&mut self, workspace: &str, kind: PaneKind, id: String, cx: &mut App) {
        if kind == PaneKind::Claude
            && let Some(daemon) = self.agents.clone()
        {
            self.attach_agent(&daemon, (workspace, id), cx);
            return;
        }
        if kind == PaneKind::Claude {
            self.attach_hosted(&id, cx);
            return;
        }
        let cwd = self.root.join(workspace);
        let size = self.pane_size();
        self.start(id, kind, &request(kind, cwd, size), cx);
    }

    /// The size of the pane last used, else the one remembered.
    fn pane_size(&mut self) -> (u16, u16) {
        let drawn = self
            .recent
            .newest()
            .and_then(|id| match self.slots.get(id)? {
                Slot::Live(pane) => pane.grid(),
                Slot::Failed(_) => None,
            });
        self.size = drawn.unwrap_or(self.size);
        self.size
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.slots.contains_key(id)
    }

    pub(crate) fn orchestrator_id() -> String {
        session_id(ORCHESTRATOR, PaneKind::Claude)
    }

    pub(crate) fn ensure_orchestrator(&mut self, daemon: Option<&Daemon>, cx: &mut App) {
        let id = Self::orchestrator_id();
        if self.is_over(&id) || matches!(self.slots.get(&id), Some(Slot::Failed(_))) {
            self.close(&id);
        }
        let slot = id.clone();
        match self.agents.clone().or_else(|| daemon.cloned()) {
            Some(daemon) => self.attach_agent(&daemon, (ORCHESTRATOR, id), cx),
            None => {
                self.slots.insert(
                    id,
                    Slot::Failed("No server: terminal unavailable".to_owned()),
                );
            }
        }
        self.keep(slot, (ORCHESTRATOR, PaneKind::Claude));
    }

    /// Marks the slot as just used and drops the panes over the cap. Dropping detaches: the program runs on and a
    /// later attach replays it. An editor is kept, since its exit is read from the pane.
    fn keep(&mut self, id: String, (workspace, kind): (&str, PaneKind)) {
        if matches!(self.slots.get(&id), Some(Slot::Live(_))) {
            self.recent.touch(&id);
        }
        self.owners.insert(id, (workspace.to_owned(), kind));
        let (owners, shown) = (&self.owners, &self.shown);
        let pinned = |id: &str| {
            matches!(owners.get(id), Some((_, PaneKind::Editor)))
                || shown.iter().any(|kept| kept == id)
        };
        for gone in self.recent.evict(self.cap, pinned) {
            self.slots.remove(&gone);
            self.owners.remove(&gone);
        }
    }

    /// Closes the panes of every workspace `listed` does not name; the orchestrator's stays.
    pub(crate) fn retain(&mut self, listed: impl Fn(&str) -> bool) {
        let gone: Vec<String> = self
            .owners
            .iter()
            .filter(|(_, (workspace, _))| workspace != ORCHESTRATOR && !listed(workspace))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            self.close(&id);
        }
        self.resumes.retain(|workspace, _| listed(workspace));
    }

    /// Never starts a session: one made here would carry none of the workspace's launch arguments, environment or supervisor.
    /// While there is none the pane says so, and the next call tries again.
    fn attach_hosted(&mut self, id: &str, cx: &mut App) {
        if matches!(self.slots.get(id), Some(Slot::Live(_))) {
            return;
        }
        let size = self.pane_size();
        let slot = match TerminalPane::attach(
            self.client.clone(),
            (id, PaneKind::Claude),
            size,
            self.pane_config(PaneKind::Claude),
            cx,
        ) {
            Ok(pane) => Slot::Live(Box::new(pane)),
            Err(error) => Slot::Failed(error.to_string()),
        };
        self.slots.insert(id.to_owned(), slot);
    }

    /// Asks the server to ensure the session, then attaches. Nothing is spawned here.
    fn attach_agent(&mut self, daemon: &Daemon, (workspace, slot): (&str, String), cx: &mut App) {
        if self.slots.contains_key(&slot) {
            return;
        }
        let size = self.pane_size();
        let opened = agent_attach::ensure(daemon, workspace).and_then(|agent| {
            let pane = TerminalPane::attach(
                self.client.clone(),
                (&agent.id, PaneKind::Claude),
                size,
                self.pane_config(PaneKind::Claude),
                cx,
            )
            .map_err(|error| error.to_string())?;
            if let Some(session) = agent.session {
                self.resumes.insert(workspace.to_owned(), session);
            }

            Ok(pane)
        });
        let made = opened.map_or_else(Slot::Failed, |pane| Slot::Live(Box::new(pane)));
        self.slots.insert(slot, made);
    }

    pub(crate) fn has_file(&self, workspace: &str, file: &Path) -> bool {
        self.root.join(workspace).join(file).is_file()
    }

    /// Where the root `config.yml` and the workspaces are.
    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    /// Returns the session id. One editor runs per file: asking again for the same file returns the one still running.
    pub(crate) fn open_editor(
        &mut self,
        workspace: &str,
        (file, line): (&Path, Option<u32>),
        cx: &mut App,
    ) -> String {
        let id = editor_session_id(workspace, file);
        if self.slots.contains_key(&id) {
            self.keep(id.clone(), (workspace, PaneKind::Editor));
            return id;
        }
        match editor_argv(editor_command(&self.root).as_deref(), file, line) {
            Ok(argv) => {
                let (columns, rows) = self.pane_size();
                let request = editor_request(argv, self.root.join(workspace), columns, rows);
                self.start(id.clone(), PaneKind::Editor, &request, cx);
            }
            Err(error) => {
                self.slots
                    .insert(id.clone(), Slot::Failed(error.to_string()));
            }
        }
        self.keep(id.clone(), (workspace, PaneKind::Editor));
        id
    }

    fn start(&mut self, id: String, kind: PaneKind, request: &SpawnRequest, cx: &mut App) {
        if self.slots.contains_key(&id) {
            return;
        }
        let slot = match TerminalPane::open(
            self.client.clone(),
            (&id, kind),
            request,
            self.pane_config(kind),
            cx,
        ) {
            Ok(pane) => Slot::Live(Box::new(pane)),
            Err(error) => Slot::Failed(error.to_string()),
        };
        self.slots.insert(id, slot);
    }

    /// Ended or never started: an editor pane closes then.
    pub(crate) fn is_over(&self, id: &str) -> bool {
        match self.slots.get(id) {
            Some(Slot::Live(pane)) => pane.has_exited(),
            Some(Slot::Failed(_)) | None => false,
        }
    }

    /// Removes the failed pane so the tab keeps its own.
    pub(crate) fn take_failure(&mut self, id: &str) -> Option<String> {
        match self.slots.remove(id)? {
            Slot::Failed(message) => Some(message),
            live @ Slot::Live(_) => {
                self.slots.insert(id.to_owned(), live);
                None
            }
        }
    }

    /// Asking for it again starts it anew.
    pub(crate) fn close(&mut self, id: &str) {
        self.slots.remove(id);
        self.owners.remove(id);
        self.recent.forget(id);
    }

    /// Without Enter, so the user sees it first. Says why when there is no shell pane or no session on record.
    pub(crate) fn resume_in_shell(&self, workspace: &str) -> Result<(), String> {
        let Some(Slot::Live(pane)) = self.slots.get(&session_id(workspace, PaneKind::Shell)) else {
            return Err("No shell pane".to_owned());
        };
        let line = if self.agents.is_some() {
            self.resumes
                .get(workspace)
                .and_then(|session| resume_command(workspace, session))
        } else {
            let origin = self
                .root
                .join(".overbridge")
                .join("agent")
                .join(format!("{workspace}.origin.json"));
            let text = std::fs::read_to_string(&origin)
                .map_err(|error| format!("{}: {error}", origin.display()))?;
            resume_line(workspace, &text)
        }
        .ok_or_else(|| "No session recorded yet".to_owned())?;
        pane.paste(&line);
        Ok(())
    }

    pub(crate) fn type_into(&self, id: &str, keys: &str) -> bool {
        match self.slots.get(id) {
            Some(Slot::Live(pane)) if !pane.has_exited() && pane.status().is_none() => {
                pane.type_keys(keys);
                true
            }
            Some(Slot::Live(_) | Slot::Failed(_)) | None => false,
        }
    }

    pub(crate) fn focus_handle(&self, id: &str, cx: &App) -> Option<FocusHandle> {
        match self.slots.get(id)? {
            Slot::Live(pane) => Some(pane.focus_handle(cx)),
            Slot::Failed(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn is_visible(&self, id: &str) -> Option<bool> {
        match self.slots.get(id) {
            Some(Slot::Live(pane)) => Some(pane.is_visible()),
            Some(Slot::Failed(_)) | None => None,
        }
    }

    pub(crate) fn hide_all(&self) {
        for slot in self.slots.values() {
            if let Slot::Live(pane) = slot {
                pane.set_visible(false);
            }
        }
    }

    /// The panes on screen: they repaint and the cap spares them.
    pub(crate) fn show(&mut self, ids: Vec<String>) {
        for (other, slot) in &self.slots {
            if let Slot::Live(pane) = slot {
                pane.set_visible(ids.contains(other));
            }
        }
        self.shown = ids;
    }

    /// Tells every other pane it is hidden, so it stops sending frames to the window.
    pub(crate) fn view(&mut self, id: &str) -> Result<AnyElement, String> {
        self.show(vec![id.to_owned()]);
        self.element(id)
    }

    /// The rows of each live pane last shown.
    pub(crate) fn shown_text(&self, cx: &App) -> Vec<String> {
        self.shown
            .iter()
            .filter_map(|id| match self.slots.get(id) {
                Some(Slot::Live(pane)) if pane.is_visible() => Some(pane.text(cx)),
                Some(Slot::Live(_) | Slot::Failed(_)) | None => None,
            })
            .flatten()
            .collect()
    }

    /// Leaves what is shown as it is, for one of several panes on screen.
    pub(crate) fn element(&mut self, id: &str) -> Result<AnyElement, String> {
        if matches!(self.slots.get(id), Some(Slot::Live(_))) {
            self.recent.touch(id);
        }
        match self.slots.get_mut(id) {
            Some(Slot::Live(pane)) => Ok(pane.view()),
            Some(Slot::Failed(message)) => Err(message.clone()),
            None => Err("Not started".to_owned()),
        }
    }
}

/// The bundled monospace face resolves with no fontconfig.
pub(crate) fn pane_config(kind: PaneKind, theme: &Theme) -> PaneConfig {
    let mut config = PaneConfig::default();
    config.view.font_family = crate::fonts::MONO.into();
    config.view.font_size = f32::from(text::CODE.size);
    config.view.line_height = f32::from(text::CODE.line_height);
    config.view.ligatures = kind == PaneKind::Editor;
    config.view.palette = Palette::from(theme);

    config
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use gpui::TestAppContext;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::test_obd::fake_obd;
    use crate::test_ptyd::{Attach, fake_host};

    fn scratch(name: &str) -> PathBuf {
        let root = PathBuf::from("/tmp").join(format!("obg-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).unwrap_or_default();

        root
    }

    fn terminals(root: &Path, attach: bool) -> Terminals {
        let mut terminals = Terminals::new(root.to_path_buf(), Theme::darcula());
        if attach {
            let (daemon, _) = fake_obd(root, r#"{"id":"agent-ws1"}"#, "{}");
            terminals.attach_agents(Some(daemon));
        }

        terminals
    }

    /// The pane reads on its own thread, so this waits for the exit to arrive.
    fn until_ended(terminals: &Terminals, cx: &TestAppContext) {
        let begun = Instant::now();
        while !terminals.is_over("agent-ws1") {
            assert!(
                begun.elapsed() < Duration::from_secs(5),
                "no exit: {:?}",
                match terminals.slots.get("agent-ws1") {
                    Some(Slot::Live(pane)) => pane.status(),
                    Some(Slot::Failed(message)) => Some(format!("failed: {message}")),
                    None => None,
                }
            );
            cx.run_until_parked();
            std::thread::yield_now();
        }
    }

    #[gpui::test]
    fn a_held_workspace_gets_no_agent_pane_until_released(cx: &TestAppContext) {
        cx.executor().allow_parking();
        let root = scratch("held");
        let _host = fake_host(&root, []);
        let mut terminals = terminals(&root, true);
        cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));

        terminals.hold("ws1");
        cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));
        let held = terminals.slots.contains_key("agent-ws1");
        terminals.release("ws1");
        cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));

        assert_eq!(
            (held, terminals.slots.contains_key("agent-ws1")),
            (false, true)
        );
        std::fs::remove_dir_all(&root).expect("removed");
    }

    #[gpui::test]
    fn an_exited_agent_pane_gives_way_only_to_a_running_replacement(cx: &TestAppContext) {
        cx.executor().allow_parking();
        for attach in [false, true] {
            let root = scratch(if attach { "revive-on" } else { "revive-off" });
            let host = fake_host(&root, [Attach::Exit]);
            let mut terminals = terminals(&root, attach);
            cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));
            until_ended(&terminals, cx);

            host.lock().expect("lock").running = false;
            let quit = terminals.replacement_check("ws1").map(|check| check());
            host.lock().expect("lock").running = true;
            let back = terminals.replacement_check("ws1").map(|check| check());
            let replaced = cx.update(|cx| terminals.replace_agent("ws1", cx));

            assert_eq!(
                (quit, back, replaced, terminals.type_into("agent-ws1", "")),
                (Some(false), Some(true), true, true),
                "attach {attach}"
            );
            std::fs::remove_dir_all(&root).expect("removes");
        }
    }

    #[gpui::test]
    fn opening_the_agent_pane_again_takes_a_replacement_or_retries_a_failure(cx: &TestAppContext) {
        cx.executor().allow_parking();
        for (name, first) in [
            ("reopen-exit", Attach::Exit),
            ("reopen-fail", Attach::Refuse),
        ] {
            let root = scratch(name);
            let ends = matches!(first, Attach::Exit);
            fake_host(&root, [first]);
            let mut terminals = terminals(&root, true);
            cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));
            if ends {
                until_ended(&terminals, cx);
            }

            cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));

            assert!(terminals.type_into("agent-ws1", ""), "{name}");
            std::fs::remove_dir_all(&root).expect("removes");
        }
    }

    #[gpui::test]
    fn changing_host_drops_the_open_panes(cx: &TestAppContext) {
        cx.executor().allow_parking();
        let root = scratch("rehost");
        fake_host(&root, [Attach::Hold]);
        let mut terminals = terminals(&root, false);
        cx.update(|cx| terminals.ensure("ws1", PaneKind::Claude, cx));

        terminals.use_host(&root.join("other.sock"));

        assert!(!terminals.has("agent-ws1"));
        std::fs::remove_dir_all(&root).expect("removes");
    }

    #[test]
    fn only_the_editor_pane_draws_ligatures() {
        let kinds = [PaneKind::Claude, PaneKind::Shell, PaneKind::Editor];

        assert_eq!(
            kinds.map(|kind| pane_config(kind, &Theme::darcula()).view.ligatures),
            [false, false, true]
        );
    }

    #[test]
    fn the_resume_line_needs_a_plain_session_id() {
        let cases = [
            (
                r#"{"turn":"t","session":"3f2a-91_b"}"#,
                Some("ob agent-exec w -- claude --resume 3f2a-91_b"),
            ),
            (r#"{"turn":"t"}"#, None),
            (r#"{"session":""}"#, None),
            (r#"{"session":"x; rm -rf ~"}"#, None),
            (r#"{"session":7}"#, None),
            ("not json", None),
        ];
        for (origin, expect) in cases {
            assert_eq!(resume_line("w", origin).as_deref(), expect, "{origin}");
        }
    }

    #[test]
    fn the_root_is_the_variable_else_the_workspaces_folder_of_home() {
        let cases = [
            (vec![("OVERBRIDGE_ROOT", "/r")], "/r"),
            (
                vec![("OVERBRIDGE_ROOT", ""), ("HOME", "/h")],
                "/h/workspaces",
            ),
            (vec![("HOME", "/h")], "/h/workspaces"),
        ];
        for (vars, expect) in cases {
            let lookup = |name: &str| {
                vars.iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            };
            assert_eq!(root_from(lookup), PathBuf::from(expect), "{vars:?}");
        }
    }

    #[test]
    fn the_socket_sits_under_the_dot_overbridge_folder() {
        assert_eq!(
            socket(Path::new("/r")),
            PathBuf::from("/r/.overbridge/session.sock")
        );
    }

    #[test]
    fn the_root_config_editor_wins_over_the_environment() {
        let root = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            root.path().join(ob_config::ROOT_CONFIG_FILE),
            "editor: myed\n",
        )
        .expect("writes");

        assert_eq!(editor_command(root.path()).as_deref(), Some("myed"));
    }

    #[test]
    fn a_target_splits_into_file_and_line() {
        let cases = [
            ("src/a.rs:42", ("src/a.rs", Some(42))),
            ("src/a.rs", ("src/a.rs", None)),
            ("a:b", ("a:b", None)),
        ];
        for (text, (file, line)) in cases {
            assert_eq!(split_target(text), (PathBuf::from(file), line), "{text}");
        }
    }

    #[test]
    fn a_claude_pane_starts_claude_in_the_workspace() {
        let request = request(PaneKind::Claude, PathBuf::from("/r/w"), (80, 24));
        assert_eq!(
            (request.argv, request.cwd, request.columns, request.rows),
            (vec!["claude".to_owned()], PathBuf::from("/r/w"), 80, 24)
        );
        assert_eq!(
            request.env.get("COLORTERM").map(String::as_str),
            Some("truecolor")
        );
    }
}
