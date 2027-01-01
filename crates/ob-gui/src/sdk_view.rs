//! A workspace's SDK view: its agent run as a message stream, in the pane the terminal otherwise has.
//! One driver at a time, so a switch stops one before the other starts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::time::Duration;

use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    Styled as _, Task, Window, div, px, rgb,
};
use ob_gui_api::control_ids::{SDK_VIEW_START, SDK_VIEW_TOGGLE};
use ob_gui_api::metrics::space;
use ob_gui_api::{Key, KeyOutcome};
use ob_gui_api::{Pane as _, Token};
use ob_gui_chat::{ChatSection, PromptPane, SessionState, SlashCommand};
use ob_gui_fixture::Scenario;
use ob_gui_views::{FetchError, ViewKey};
use serde::Deserialize;

use super::{PAD, Shell, agent_start_glue};

#[path = "sdk_composer.rs"]
mod composer;
use crate::controls::button::{Button, Variant};
use crate::daemon::Daemon;
use crate::orchestrator_thread::OrchestratorThread;
use crate::terminals::Terminals;

#[path = "sdk_ask.rs"]
mod ask_view;

/// Taking over waits for the terminal agent to leave and for `claude` to start.
const LIMIT: Duration = Duration::from_secs(90);

#[derive(Deserialize)]
struct Read {
    state: SessionState,
    #[serde(default)]
    queued: Vec<String>,
    #[serde(default)]
    turning: bool,
    #[serde(default)]
    events: Vec<Said>,
}

/// What the message box reads from the events: the mode a session says and the commands it takes.
#[derive(Deserialize)]
struct Said {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    commands: Vec<SlashCommand>,
}

#[derive(Default)]
struct Pane {
    thread: OrchestratorThread,
    session: SessionState,
    ask: PromptPane,
    /// Per waiting request, so a refused answer finds its words again.
    fields: BTreeMap<String, ask_view::Fields>,
    queued: Vec<String>,
    turning: bool,
    mode: Option<String>,
    commands: Vec<SlashCommand>,
    errors: usize,
    refused: usize,
    inputs: Option<composer::Inputs>,
}

impl Pane {
    fn apply(&mut self, body: Result<String, String>) -> bool {
        let read = body
            .as_deref()
            .ok()
            .and_then(|body| serde_json::from_str::<Read>(body).ok());
        let moved = read.is_some_and(|read| {
            self.errors = read
                .events
                .iter()
                .filter(|said| said.kind == "error")
                .count();
            // the latest of each holds
            let mode = read
                .events
                .iter()
                .rev()
                .filter(|said| said.kind == "session")
                .find_map(|said| said.mode.clone());
            let commands = read
                .events
                .into_iter()
                .rev()
                .find(|said| said.kind == "commands")
                .map(|said| said.commands);
            self.queued = read.queued;
            self.turning = read.turning;
            self.mode = mode;
            // a read from past the start need not repeat them
            if let Some(commands) = commands {
                self.commands = commands;
            }
            std::mem::replace(&mut self.session, read.state) != read.state
        });

        let drawn = self.thread.apply(body);
        let asked = self.ask.sync(self.thread.waiting());
        let waiting = self.thread.waiting();
        self.fields
            .retain(|id, _| waiting.iter().any(|pending| pending.id == *id));

        drawn || asked || moved
    }
}

#[derive(Default)]
pub(super) struct SdkViews {
    /// Both `gui-chat` settings are on.
    offered: bool,
    chosen: BTreeSet<String>,
    panes: BTreeMap<String, Pane>,
    switching: BTreeSet<String>,
    turns: Turns,
    /// Whose questions this frame draws; only they take number keys.
    drawn: Option<String>,
}

impl SdkViews {
    #[cfg(test)]
    pub(super) fn picked(&self, ws: &str, question: usize, option: usize) -> bool {
        self.panes
            .get(ws)
            .and_then(|pane| pane.ask.form())
            .is_some_and(|form| form.picked(question, option))
    }

    #[cfg(test)]
    pub(super) fn write(&mut self, ws: &str, question: usize, text: &str) {
        if let Some(pane) = self.panes.get_mut(ws) {
            pane.ask.write(question, text);
        }
    }

    #[cfg(test)]
    pub(super) fn own_field(&self, ws: &str, question: usize, cx: &gpui::App) -> Option<String> {
        let pane = self.panes.get(ws)?;
        pane.fields.get(pane.ask.front()?)?.text(question, cx)
    }

    /// The choices `saved`, and the one a stub scenario brings.
    pub(super) fn opened(
        chat: &ChatSection,
        stub: Option<Scenario>,
        saved: &BTreeSet<String>,
    ) -> Self {
        let scripted = stub.and_then(Scenario::sdk_view).map(str::to_owned);

        Self::new(
            chat.enabled && chat.sessions,
            saved.iter().cloned().chain(scripted).collect(),
        )
    }

    pub(super) fn new(offered: bool, chosen: BTreeSet<String>) -> Self {
        Self {
            offered,
            chosen,
            ..Self::default()
        }
    }

    pub(super) fn hold_all(&self, mut terminals: Terminals) -> Terminals {
        for ws in self.held() {
            terminals.hold(ws);
        }
        terminals
    }

    pub(super) fn shows(&self, ws: &str) -> bool {
        self.offered && self.chosen.contains(ws)
    }

    pub(super) const fn chosen(&self) -> &BTreeSet<String> {
        &self.chosen
    }

    /// The workspaces no terminal agent may start for.
    pub(super) fn held(&self) -> impl Iterator<Item = &str> {
        self.chosen
            .iter()
            .filter(|_| self.offered)
            .map(String::as_str)
    }

    pub(super) fn running(&self, ws: &str) -> bool {
        self.shows(ws)
            && self
                .panes
                .get(ws)
                .is_some_and(|pane| pane.session == SessionState::Running)
    }

    /// A command was refused, so what was picked may not be what runs.
    fn refused(&mut self, ws: &str) {
        if let Some(pane) = self.panes.get_mut(ws) {
            pane.refused = pane.refused.saturating_add(1);
        }
    }

    /// What the session of `ws` lists.
    fn commands(&self, ws: &str) -> &[SlashCommand] {
        self.panes
            .get(ws)
            .map_or(&[], |pane| pane.commands.as_slice())
    }

    fn keep(&mut self, ws: &str, inputs: composer::Inputs) {
        if let Some(pane) = self.panes.get_mut(ws) {
            pane.inputs = Some(inputs);
        }
    }

    pub(super) fn thread(&self, ws: &str) -> Option<&OrchestratorThread> {
        self.panes.get(ws).map(|pane| &pane.thread)
    }

    pub(super) fn thread_mut(&mut self, ws: &str) -> Option<&mut OrchestratorThread> {
        self.panes.get_mut(ws).map(|pane| &mut pane.thread)
    }

    #[cfg(test)]
    pub(super) fn answers(&self, ws: &str) -> Option<BTreeMap<String, String>> {
        self.panes.get(ws)?.ask.form()?.answers()
    }

    /// Changes what is picked for `ws`'s questions.
    fn asked(&mut self, ws: &str, change: impl FnOnce(&mut PromptPane)) {
        if let Some(pane) = self.panes.get_mut(ws) {
            change(&mut pane.ask);
        }
    }
}

/// One workspace's commands reach obd one at a time, in the order they were made.
#[derive(Default)]
struct Turns(BTreeMap<String, async_channel::Receiver<()>>);

impl Turns {
    fn take<T, F: FnOnce() -> T>(
        &mut self,
        ws: &str,
        work: F,
    ) -> impl Future<Output = T> + use<T, F> {
        let (done, gone) = async_channel::bounded::<()>(1);
        let before = self.0.insert(ws.to_owned(), gone);

        async move {
            if let Some(before) = before {
                let _closed = before.recv().await;
            }
            let out = work();
            drop(done);
            out
        }
    }
}

/// Asks obd to hand the workspace's conversation to the other driver.
fn ask(daemon: &Daemon, token: &str, ws: &str, sdk: bool) -> Result<(), String> {
    let (verb, body) = if sdk {
        ("start", r#"{"takeover":true}"#)
    } else {
        ("stop", r#"{"idle":true}"#)
    };
    post(daemon, token, ws, verb, body)
}

fn post(daemon: &Daemon, token: &str, ws: &str, verb: &str, body: &str) -> Result<(), String> {
    let reply = daemon
        .post_as_human(&format!("/chat/{ws}/{verb}"), token, body)
        .map_err(|error| error.to_string())?;
    if reply.status == 200 {
        return Ok(());
    }

    Err(serde_json::from_str::<serde_json::Value>(&reply.body)
        .ok()
        .and_then(|body| body.get("error")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| format!("status {}", reply.status)))
}

/// Asks `ws`'s session to do `body` off the window's thread; none, with why reported, when it cannot.
fn post_command(
    shell: &mut Shell,
    ws: &str,
    body: &serde_json::Value,
    cx: &Context<'_, Shell>,
) -> Option<Task<Result<(), String>>> {
    let daemon = shell.reach.daemon.clone()?;
    let Some(token) = shell.reach.actions.human_token() else {
        shell.report("Not sent: no human token, so only a person's window may steer a session");
        return None;
    };
    let (ws, body) = (ws.to_owned(), body.to_string());

    let sent = shell.sdk.turns.take(&ws.clone(), move || {
        post(&daemon, &token, &ws, "command", &body)
    });

    Some(cx.background_executor().spawn(sent))
}

/// Whether `ws`'s message box has the keyboard.
pub(super) fn typing(shell: &Shell, ws: &str, window: &Window, cx: &gpui::App) -> bool {
    let inputs = shell
        .sdk
        .panes
        .get(ws)
        .and_then(|pane| pane.inputs.as_ref());

    inputs.is_some_and(|inputs| composer::typing(inputs, window, cx))
}

/// [`post_command`] that only reports a refusal.
pub(super) fn tell(
    shell: &mut Shell,
    ws: &str,
    body: &serde_json::Value,
    cx: &mut Context<'_, Shell>,
) {
    let Some(asked) = post_command(shell, ws, body, cx) else {
        shell.sdk.refused(ws);
        cx.notify();
        return;
    };
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let Err(why) = asked.await else { return };
        this.update(cx, |shell, cx| {
            shell.sdk.refused(&ws);
            shell.report(format!("{ws}: {why}"));
            cx.notify();
        })
        .unwrap_or_default();
    })
    .detach();
}

/// Changes `ws`'s questions and sends whatever that answered.
fn answer(
    shell: &mut Shell,
    ws: &str,
    change: impl FnOnce(&mut PromptPane),
    cx: &mut Context<'_, Shell>,
) {
    shell.sdk.asked(ws, change);
    let replies: Vec<_> = shell
        .sdk
        .panes
        .get_mut(ws)
        .into_iter()
        .flat_map(|pane| std::iter::from_fn(|| pane.ask.take_reply()))
        .collect();
    for reply in replies {
        let Some(command) = reply.command() else {
            continue;
        };
        let daemon = shell.reach.daemon.clone();
        let token = shell.reach.actions.human_token();
        let (ws, id, body) = (ws.to_owned(), reply.id, command.to_string());
        cx.spawn(async move |this, cx| {
            let asked = ws.clone();
            let sent = cx
                .background_executor()
                .spawn(async move {
                    let daemon = daemon.ok_or("no server")?;
                    let token = token.ok_or("no human token: only a person's window may answer")?;
                    post(&daemon, &token, &asked, "command", &body)
                })
                .await;
            if let Err(why) = sent {
                this.update(cx, |shell, cx| unsent(shell, &ws, &id, &why, cx))
                    .unwrap_or_default();
            }
        })
        .detach();
    }
    cx.notify();
}

fn unsent(shell: &mut Shell, ws: &str, id: &str, why: &str, cx: &mut Context<'_, Shell>) {
    shell.report(format!("{ws}: answer not sent: {why}"));
    if let Some(pane) = shell.sdk.panes.get_mut(ws) {
        pane.ask.forget(id);
        pane.ask.sync(pane.thread.waiting());
    }
    cx.notify();
}

/// Makes the text fields of the shown workspace's questions, which needs the window.
pub(super) fn prepare(shell: &mut Shell, window: &mut Window, cx: &mut Context<'_, Shell>) {
    shell.sdk.drawn = None;
    let Some(ws) = shell.controller.panel_workspace().map(str::to_owned) else {
        return;
    };
    let Some(pane) = shell.sdk.panes.get_mut(&ws) else {
        return;
    };
    let Some(id) = pane.ask.front().map(str::to_owned) else {
        return;
    };
    let Some(form) = pane.ask.form() else {
        return;
    };
    pane.fields
        .entry(id)
        .or_insert_with(|| ask_view::Fields::new(&ws, form.questions().len(), window, cx))
        .show(&form, window, cx);
}

/// A number key picks in the shown workspace's current question.
pub(super) fn ask_key(shell: &mut Shell, key: &Key, cx: &mut Context<'_, Shell>) -> bool {
    let number = key.name.parse::<usize>().is_ok_and(|number| number > 0);
    let Some(ws) = shell.controller.panel_workspace().map(str::to_owned) else {
        return false;
    };
    if !number || shell.sdk.drawn.as_ref() != Some(&ws) {
        return false;
    }
    let taken =
        shell.sdk.panes.get_mut(&ws).is_some_and(|pane| {
            pane.ask.form().is_some() && pane.ask.key(key) == KeyOutcome::Consumed
        });
    if taken {
        cx.notify();
    }

    taken
}

/// A switched stub scenario brings its own chat settings and SDK view.
pub(super) fn stubbed(scenario: Scenario, sock: Option<PathBuf>, cx: &Context<'_, Shell>) {
    cx.spawn(async move |this, cx| {
        let chat = cx
            .background_executor()
            .spawn(async move { super::chat_section(sock.as_deref()) })
            .await;
        this.update(cx, |shell, cx| apply_stub(shell, scenario, chat, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn apply_stub(
    shell: &mut Shell,
    scenario: Scenario,
    chat: ChatSection,
    cx: &mut Context<'_, Shell>,
) {
    // a later switch overtakes this read
    if shell
        .reach
        .stub
        .as_ref()
        .map(ob_gui_fixture::Server::scenario)
        != Some(scenario)
    {
        return;
    }
    let held: Vec<String> = shell.sdk.held().map(str::to_owned).collect();
    for ws in held {
        shell.panes.terminals.release(&ws);
    }
    shell.chat = chat;
    shell.sdk = SdkViews::opened(&shell.chat, Some(scenario), &BTreeSet::new());
    for ws in shell.sdk.held() {
        shell.panes.terminals.hold(ws);
    }
    cx.notify();
}

/// What the state lines of a stub window say the SDK view of `ws` draws.
pub(super) fn facts(shell: &Shell, ws: &str, cx: &gpui::App) -> Vec<String> {
    // a pane stays cached while a maximized diff or another content hides it
    let drawn = shell.sdk.drawn.as_deref() == Some(ws);
    let Some(pane) = shell.sdk.panes.get(ws).filter(|_| drawn) else {
        return Vec::new();
    };
    let state = format!("sdk-view {:?}", pane.session).to_lowercase();
    let thread = pane.thread.facts().map(|line| format!("sdk-thread {line}"));
    // the message box stands only under a running session
    let composer = if pane.session == SessionState::Running {
        composer::facts(
            pane.inputs.as_ref(),
            &pane.queued,
            pane.mode.as_deref(),
            &pane.commands,
            cx,
        )
    } else {
        Vec::new()
    };

    std::iter::once(state)
        .chain(thread)
        .chain(composer)
        .collect()
}

fn switch(shell: &mut Shell, ws: &str, sdk: bool, cx: &mut Context<'_, Shell>) {
    let Some(daemon) = shell
        .reach
        .daemon
        .as_ref()
        .map(|daemon| daemon.within(LIMIT))
    else {
        return;
    };
    let Some(token) = shell.reach.actions.human_token() else {
        shell.report("Not switched: no human token, so only a person's window may switch");
        cx.notify();
        return;
    };
    if !shell.sdk.switching.insert(ws.to_owned()) {
        return;
    }
    if sdk {
        // held before asking, so nothing starts a terminal agent beside the chat session
        shell.panes.terminals.hold(ws);
    }
    cx.notify();
    let ws = ws.to_owned();
    cx.spawn(async move |this, cx| {
        let asked = ws.clone();
        let answer = cx
            .background_executor()
            .spawn(async move { ask(&daemon, &token, &asked, sdk) })
            .await;
        this.update(cx, |shell, cx| switched(shell, &ws, sdk, &answer, cx))
            .unwrap_or_default();
    })
    .detach();
}

fn switched(
    shell: &mut Shell,
    ws: &str,
    sdk: bool,
    answer: &Result<(), String>,
    cx: &mut Context<'_, Shell>,
) {
    shell.sdk.switching.remove(ws);
    cx.notify();
    if let Err(why) = answer {
        shell.report(format!("{ws}: not switched: {why}"));
    }
    let next = After::of((answer.is_ok(), sdk), shell.sdk.shows(ws));
    if answer.is_ok() {
        if sdk {
            shell.sdk.chosen.insert(ws.to_owned());
        } else {
            shell.sdk.chosen.remove(ws);
        }
        shell.sdk.panes.remove(ws);
        shell.save_layout(cx);
    }
    match next {
        After::Stay => {}
        After::Terminal => {
            shell.panes.terminals.release(ws);
            agent_start_glue::start(shell, ws, cx);
        }
        After::SdkView => refresh(shell, ws, cx),
    }
}

/// What the pane turns to once obd has answered a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum After {
    Stay,
    Terminal,
    SdkView,
}

impl After {
    /// A refused or failed start may have stopped the terminal agent already, so it is started again.
    const fn of(asked: (bool, bool), shown: bool) -> Self {
        match asked {
            (true, true) => Self::SdkView,
            (true, false) => Self::Terminal,
            (false, true) if !shown => Self::Terminal,
            (false, _) => Self::Stay,
        }
    }
}

fn refresh(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    shell
        .sdk
        .panes
        .entry(ws.to_owned())
        .or_insert_with(|| Pane {
            thread: OrchestratorThread::of(ws),
            ..Pane::default()
        });
    shell.read_view(ViewKey::Chat(ws.to_owned()), cx);
}

/// A read of `/view/chat/<ws>` arrived.
pub(super) fn read(
    shell: &mut Shell,
    key: &ViewKey,
    body: Result<&str, &FetchError>,
    cx: &mut Context<'_, Shell>,
) {
    if let ViewKey::Chat(ws) = key
        && let Some(pane) = shell.sdk.panes.get_mut(ws)
        && pane.apply(body.map(str::to_owned).map_err(ToString::to_string))
    {
        cx.notify();
    }
}

/// Whether a change that arrived during a read is still worth reading.
pub(super) fn wants(shell: &Shell, key: &ViewKey) -> bool {
    matches!(key, ViewKey::Chat(ws) if shell.sdk.shows(ws))
}

/// obd published `chat:<ws>`. An empty `ws` asks again about every open view, after events were missed.
pub(super) fn changed(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) {
    let open: Vec<String> = shell
        .sdk
        .panes
        .keys()
        .filter(|open| (ws.is_empty() || *open == ws) && shell.sdk.shows(open))
        .cloned()
        .collect();
    for ws in open {
        refresh(shell, &ws, cx);
    }
}

/// The header's button to the other view.
pub(super) fn toggle(shell: &Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    if !shell.sdk.offered || shell.reach.daemon.is_none() {
        return None;
    }
    let sdk = !shell.sdk.shows(ws);
    let label = if sdk { "SDK view" } else { "Claude Code view" };
    let weak = cx.weak_entity();
    let ws = ws.to_owned();
    let button = Button::new("sdk-view", label, &shell.theme)
        .disabled(shell.sdk.switching.contains(&ws))
        .on_press(SDK_VIEW_TOGGLE, move |_, window, cx| {
            let _gone = weak.update(cx, |shell, cx| {
                if sdk {
                    window.focus(&shell.focus, cx);
                }
                switch(shell, &ws, sdk, cx);
            });
        });

    Some(
        div()
            .debug_selector(|| "sdk-view".into())
            .child(button)
            .into_any_element(),
    )
}

/// What stands in the terminal's place, unless the workspace is in the terminal view.
pub(super) fn area(shell: &mut Shell, ws: &str, cx: &Context<'_, Shell>) -> Option<AnyElement> {
    let muted = rgb(shell.theme.color(Token::InkMuted).hex());
    let note = |words: &'static str| div().p(px(PAD)).text_color(muted).child(words);
    if shell.sdk.switching.contains(ws) {
        return Some(note("Switching\u{2026}").into_any_element());
    }
    if !shell.sdk.shows(ws) {
        return None;
    }
    if !shell.sdk.panes.contains_key(ws) {
        refresh(shell, ws, cx);
    }
    let Some(pane) = shell.sdk.panes.get(ws) else {
        return Some(note("No server").into_any_element());
    };
    let stopped = match pane.session {
        SessionState::Running => None,
        SessionState::Ended => Some("The session ended."),
        SessionState::None => Some("No session runs."),
    };
    let thread = pane
        .thread
        .has_thread()
        .then(|| pane.thread.render(&shell.theme, &cx.weak_entity()));
    let empty = (thread.is_none() && stopped.is_none()).then(|| note("No messages yet."));
    let footer = stopped.map(|words| {
        let weak = cx.weak_entity();
        let ws = ws.to_owned();
        let start = Button::new("sdk-view-start", "Start", &shell.theme)
            .variant(Variant::Primary)
            .on_press(SDK_VIEW_START, move |_, _, cx| {
                let _gone = weak.update(cx, |shell, cx| switch(shell, &ws, true, cx));
            });

        div()
            .flex()
            .items_center()
            .gap(px(f32::from(space::S8)))
            .child(note(words))
            .child(start)
    });

    shell.sdk.drawn = Some(ws.to_owned());
    let questions = ask_view::render(
        ws,
        &pane.ask,
        pane.ask.front().and_then(|id| pane.fields.get(id)),
        &shell.theme,
        &cx.weak_entity(),
    );

    let dock = (pane.session == SessionState::Running).then(|| {
        composer::Dock {
            ws: ws.to_owned(),
            shell: cx.weak_entity(),
            theme: shell.theme.clone(),
            inputs: pane.inputs.clone(),
            queued: pane.queued.clone(),
            turning: pane.turning,
            mode: pane.mode.clone(),
            commands: pane.commands.clone(),
            failures: pane.errors.saturating_add(pane.refused),
        }
        .into_any_element()
    });

    Some(
        div()
            .debug_selector(|| "sdk-view-pane".to_owned())
            .size_full()
            .flex()
            .flex_col()
            .children(thread.map(|thread| div().flex_1().min_h_0().child(thread)))
            .children(empty)
            .children(questions)
            .children(footer)
            .children(dock)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead as _, BufReader, Read as _, Write as _};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::thread::JoinHandle;

    use pretty_assertions::assert_eq;

    use super::*;

    /// The request line and headers, lowercased.
    fn head_of(reader: &mut BufReader<UnixStream>) -> Vec<String> {
        reader
            .lines()
            .map(|line| line.expect("a header").to_lowercase())
            .take_while(|line| !line.is_empty())
            .collect()
    }

    /// Answers one request with `status` and `reply`, and returns its head lines and body.
    fn serve(
        sock: &Path,
        status: &'static str,
        reply: &'static str,
    ) -> JoinHandle<(Vec<String>, String)> {
        let listener = UnixListener::bind(sock).expect("binds");

        std::thread::spawn(move || {
            let (stream, _) = listener.accept().expect("accepts");
            let mut reader = BufReader::new(stream);
            let head = head_of(&mut reader);
            let length = head
                .iter()
                .find_map(|line| line.strip_prefix("content-length: ")?.parse().ok())
                .unwrap_or(0);
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).expect("a body");
            write!(
                reader.get_mut(),
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .expect("replies");

            (head, String::from_utf8(sent).expect("text"))
        })
    }

    #[test]
    fn a_switch_asks_as_the_user_and_says_why_it_was_refused() {
        let cases = [
            (
                (true, "200 OK", "{}"),
                (
                    "post /chat/w1/start http/1.1",
                    r#"{"takeover":true}"#,
                    Ok(()),
                ),
            ),
            (
                (false, "200 OK", "{}"),
                ("post /chat/w1/stop http/1.1", r#"{"idle":true}"#, Ok(())),
            ),
            (
                (false, "409 Conflict", r#"{"error":"a turn is running"}"#),
                (
                    "post /chat/w1/stop http/1.1",
                    r#"{"idle":true}"#,
                    Err("a turn is running".to_owned()),
                ),
            ),
        ];
        for ((sdk, status, reply), (line, body, want)) in cases {
            let dir = tempfile::tempdir_in("/tmp").expect("a short dir");
            let sock = dir.path().join("s.sock");
            let served = serve(&sock, status, reply);

            let got = ask(&Daemon::new(sock, LIMIT), "s3cret", "w1", sdk);
            let (head, sent) = served.join().expect("served");

            assert_eq!(
                (got, head.first().map(String::as_str), sent.as_str()),
                (want, Some(line), body)
            );
            assert!(head.contains(&"x-overbridge-human-token: s3cret".to_owned()));
        }
    }

    #[test]
    fn a_switch_leaves_exactly_one_driver_for_the_pane() {
        let cases = [
            ((true, true, false), After::SdkView),
            ((true, false, true), After::Terminal),
            ((false, true, false), After::Terminal),
            ((false, true, true), After::Stay),
            ((false, false, true), After::Stay),
        ];
        for ((done, sdk, shown), want) in cases {
            assert_eq!(After::of((done, sdk), shown), want, "{done} {sdk} {shown}");
        }
    }

    #[test]
    fn a_saved_choice_holds_nothing_while_the_view_is_not_offered() {
        let views = SdkViews::new(false, BTreeSet::from(["w1".to_owned()]));

        assert!(!views.shows("w1"));
        assert!(
            views.chosen().contains("w1"),
            "kept for when it is offered again"
        );
    }

    #[gpui::test(iterations = 20)]
    fn commands_leave_in_the_order_they_were_made(cx: &gpui::TestAppContext) {
        let mut turns = Turns::default();
        let left = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));

        let _sent = [1, 2, 3].map(|order| {
            let left = std::sync::Arc::clone(&left);
            cx.background_executor
                .spawn(turns.take("w1", move || left.lock().expect("unpoisoned").push(order)))
        });
        cx.background_executor.run_until_parked();

        assert_eq!(*left.lock().expect("unpoisoned"), [1, 2, 3]);
    }

    #[test]
    fn a_pane_takes_the_queue_the_turn_and_the_latest_mode_from_a_read() {
        let mut pane = Pane::default();

        pane.apply(Ok(
            r#"{"state":"running","turning":true,"queued":["next"],"events":[
            {"type":"session","id":"s","model":"m","mode":"default"},
            {"type":"error","text":"no"},
            {"type":"session","id":"s","model":"m","mode":"plan"}]}"#
                .to_owned(),
        ));

        assert_eq!(
            (pane.queued, pane.turning, pane.mode, pane.errors),
            (vec!["next".to_owned()], true, Some("plan".to_owned()), 1)
        );
    }

    #[test]
    fn a_pane_follows_its_session_and_keeps_it_while_the_server_is_away() {
        let mut pane = Pane::default();

        let got = [
            Ok(r#"{"state":"running","events":[{"type":"user","text":"hi"}]}"#.to_owned()),
            Err("down".to_owned()),
            Ok(r#"{"state":"ended","events":[{"type":"user","text":"hi"}]}"#.to_owned()),
        ]
        .map(|body| (pane.apply(body), pane.session));

        assert_eq!(
            got,
            [
                (true, SessionState::Running),
                (false, SessionState::Running),
                (true, SessionState::Ended)
            ]
        );
    }
}
