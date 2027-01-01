//! Workspace agents driven as message streams: one `claude -p` child each, over pipes. The daemon
//! owns the child and what it said, so a session outlives the window that started it.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ob_chat::{
    ChatCommand, ChatEvent, LiveStream, Permission, claude_events, gate_answer, gate_commands,
    gate_requests,
};
use ob_launch::AgentInvocation;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{Notify, mpsc, watch};
use tokio::task::{JoinError, JoinSet};
use tokio::time::MissedTickBehavior;

use crate::chat_prompts::{Rest, mark};
use crate::chat_tail::{output_file, tail};

/// The most events a session holds; older ones are dropped.
const HELD: usize = 20_000;

/// How often a running command's output is looked at.
const TAIL_EVERY: Duration = Duration::from_secs(1);

/// The most lines that wait for an agent that is not reading.
const QUEUED: usize = 256;

/// How long each agent has to leave when the daemon does.
const LEAVING_WAIT: Duration = Duration::from_secs(1);

/// How to start `ws`'s agent; `true` asks for a new conversation.
pub type Launch =
    Arc<dyn Fn(&str, bool) -> Result<AgentInvocation, ob_launch::Failure> + Send + Sync>;
pub type Publish = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("could not start the agent: {0}")]
    Launch(#[source] ob_launch::Failure),
    #[error("could not start the agent: {0}")]
    Spawn(#[source] std::io::Error),
    #[error("could not start the agent: {0}")]
    Join(#[from] JoinError),
    #[error("start refused: the workspace settings did not load (no guard hook)")]
    Unguarded,
    #[error("stopped while starting")]
    Stopped,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CommandError {
    #[error("no session")]
    NoSession,
    #[error("the agent is not reading")]
    Stuck,
    #[error(transparent)]
    Refused(#[from] ob_chat::Refused),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Events {
    pub running: bool,
    /// The cursor to read from next.
    pub next: usize,
    /// The messages that wait for the turn to end.
    pub queued: Vec<String>,
    pub turning: bool,
    pub events: Vec<ChatEvent>,
    /// The last lines of each running command, by its call.
    pub tails: BTreeMap<String, String>,
}

/// What keeps a session from being left now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Held {
    Turn,
    /// A stop left messages queued, which leaving would drop.
    Queued,
    Prompt,
}

#[derive(Default)]
struct Log {
    stream: LiveStream,
    events: Vec<ChatEvent>,
    /// The cursor of the first held event.
    dropped: usize,
    /// Dropped events that still hold: the session and the requests that wait.
    kept: Vec<ChatEvent>,
}

impl Log {
    const fn next(&self) -> usize {
        self.dropped.saturating_add(self.events.len())
    }

    fn push(&mut self, events: Vec<ChatEvent>) {
        for closed in events.iter().filter_map(closed) {
            self.kept.retain(|kept| request(kept) != Some(closed));
        }
        self.events.extend(events);
        let over = self.events.len().saturating_sub(HELD);
        for event in self.events.drain(..over) {
            keep(&mut self.kept, event);
        }
        self.dropped = self.dropped.saturating_add(over);
    }

    fn since(&self, from: usize) -> Vec<ChatEvent> {
        let kept = if from < self.dropped {
            self.kept.as_slice()
        } else {
            &[]
        };

        kept.iter()
            .chain(self.events.iter().skip(from.saturating_sub(self.dropped)))
            .cloned()
            .collect()
    }
}

/// Holds on to a dropped `event` that still says something about the session.
fn keep(kept: &mut Vec<ChatEvent>, event: ChatEvent) {
    // the latest of each holds
    let holds = matches!(
        event,
        ChatEvent::Session { .. } | ChatEvent::Commands { .. }
    );
    if holds {
        kept.retain(|kept| std::mem::discriminant(kept) != std::mem::discriminant(&event));
    }
    if let Some(done) = closed(&event) {
        kept.retain(|kept| request(kept) != Some(done));
    }
    if holds || request(&event).is_some() {
        kept.push(event);
    }
}

/// The request `event` opens.
fn request(event: &ChatEvent) -> Option<&str> {
    if let ChatEvent::PermissionRequest { request, .. } | ChatEvent::Question { request, .. } =
        event
    {
        Some(request)
    } else {
        None
    }
}

const fn closed(event: &ChatEvent) -> Option<&str> {
    if let ChatEvent::RequestClosed { request } = event {
        Some(request.as_str())
    } else {
        None
    }
}

/// A tool call of `ws`'s agent that waits to be allowed, and the folder it runs in.
#[derive(Debug, Clone)]
pub struct Waiting {
    pub ws: String,
    pub cwd: PathBuf,
    pub permission: Permission,
}

/// The view key of what waits on the user.
const REQUESTS: &str = "requests";

/// Who hears what one workspace's session says.
#[derive(Clone)]
struct Told {
    publish: Publish,
    ws: String,
    /// Where the workspace's state is recorded; none records nothing.
    meta: Option<PathBuf>,
}

impl Told {
    /// `events` were pushed to `session`'s log, whose lock is free.
    fn said(&self, session: &Session, events: &[ChatEvent], rest: Rest) {
        if events.is_empty() {
            return;
        }
        (self.publish)(&key(&self.ws));
        if !events
            .iter()
            .any(|event| request(event).is_some() || closed(event).is_some())
        {
            return;
        }
        let tool = lock(&session.log)
            .stream
            .permissions()
            .next()
            .map(|permission| permission.tool);
        if let Some(meta) = &self.meta {
            mark(meta, &self.ws, tool.as_deref(), rest);
        }
        (self.publish)(REQUESTS);
    }
}

struct Session {
    cwd: PathBuf,
    /// The agent's temporary folder, where its commands' output goes.
    tmp: Option<PathBuf>,
    /// The last lines of each running command, by its call, as last read.
    tails: Mutex<BTreeMap<String, String>>,
    log: Mutex<Log>,
    /// Lines for the agent's stdin; `None` once it is asked to stop.
    input: Mutex<Option<mpsc::Sender<String>>>,
    group: Option<Pid>,
    running: watch::Sender<bool>,
}

impl Session {
    /// The output file of each running command, by its call.
    fn outputs(&self) -> Vec<(String, PathBuf)> {
        let Some(tmp) = self.tmp.as_deref() else {
            return Vec::new();
        };
        // copied out so no file is looked for under the lock
        let (id, commands) = {
            let log = lock(&self.log);
            let Some(id) = log.stream.session_id() else {
                return Vec::new();
            };
            let commands: Vec<(String, String)> = log
                .stream
                .commands()
                .map(|(call, task)| (call.to_owned(), task.to_owned()))
                .collect();
            let id = id.to_owned();
            drop(log);
            (id, commands)
        };
        let uid = rustix::process::getuid().as_raw();

        commands
            .into_iter()
            .filter_map(|(call, task)| Some((call, output_file(tmp, uid, &id, &task)?)))
            .collect()
    }

    /// The size of each running command's output and its last lines. Reads files.
    fn look(&self) -> (Vec<(String, u64)>, BTreeMap<String, String>) {
        let outputs = self.outputs();
        let sizes = outputs
            .iter()
            .filter_map(|(call, path)| Some((call.clone(), path.metadata().ok()?.len())))
            .collect();
        let tails = outputs
            .into_iter()
            .filter_map(|(call, path)| Some((call, tail(&path)?)))
            .collect();

        (sizes, tails)
    }

    fn has_commands(&self) -> bool {
        lock(&self.log).stream.commands().next().is_some()
    }

    fn running(&self) -> bool {
        *self.running.borrow()
    }

    async fn left(&self) {
        let mut running = self.running.subscribe();
        // the sender lives as long as the session
        let _left = running.wait_for(|running| !running).await;
    }

    /// Closes the agent's input and kills what has not left in `wait`.
    async fn end(&self, wait: Duration) {
        lock(&self.input).take();
        if tokio::time::timeout(wait, self.left()).await.is_ok() {
            return;
        }
        if let Some(group) = self.group
            && self.running()
        {
            // the group may have ended between the two
            let _gone = kill_process_group(group, Signal::KILL);
        }
        let _left = tokio::time::timeout(wait, self.left()).await;
    }
}

/// Ends the session however its reader ends.
struct Ending(Arc<Session>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.running.send_replace(false);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A start under way.
struct Starting {
    /// The ended session it replaces, read until the new one is live.
    old: Option<Arc<Session>>,
    cancel: Notify,
    done: watch::Sender<bool>,
}

enum Slot {
    Starting(Arc<Starting>),
    Live(Arc<Session>),
}

impl Slot {
    fn running(&self) -> bool {
        match self {
            Self::Starting(_) => true,
            Self::Live(session) => session.running(),
        }
    }
}

#[derive(Clone)]
pub struct ChatHandle {
    slots: Arc<Mutex<BTreeMap<String, Slot>>>,
    launch: Launch,
    publish: Publish,
    meta: Option<PathBuf>,
    /// How long the agent has to show what settings it loaded.
    gate_wait: Duration,
    /// How long a stopped agent has to leave before it is killed.
    stop_wait: Duration,
}

impl std::fmt::Debug for ChatHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("ChatHandle").finish_non_exhaustive()
    }
}

impl ChatHandle {
    #[must_use]
    pub fn new(launch: Launch, publish: Publish) -> Self {
        Self {
            slots: Arc::default(),
            launch,
            publish,
            meta: None,
            gate_wait: Duration::from_secs(30),
            stop_wait: Duration::from_secs(10),
        }
    }

    /// Records in `meta` that a workspace waits on the user while its agent asks to use a tool.
    #[must_use]
    pub fn with_meta(mut self, meta: PathBuf) -> Self {
        self.meta = Some(meta);
        self
    }

    fn told(&self, ws: &str) -> Told {
        Told {
            publish: Arc::clone(&self.publish),
            ws: ws.to_owned(),
            meta: self.meta.clone(),
        }
    }

    /// Every tool call a running agent waits to be allowed, by workspace.
    #[must_use]
    pub fn permissions(&self) -> Vec<Waiting> {
        let names: Vec<String> = lock(&self.slots).keys().cloned().collect();

        names
            .iter()
            .filter_map(|ws| Some((ws, self.session(ws).filter(|session| session.running())?)))
            .flat_map(|(ws, session)| {
                let log = lock(&session.log);
                let waiting: Vec<Waiting> = log
                    .stream
                    .permissions()
                    .map(|permission| Waiting {
                        ws: ws.clone(),
                        cwd: session.cwd.clone(),
                        permission,
                    })
                    .collect();
                drop(log);

                waiting
            })
            .collect()
    }

    #[must_use]
    pub const fn with_gate_wait(mut self, wait: Duration) -> Self {
        self.gate_wait = wait;
        self
    }

    /// Whether any session runs or starts: the daemon must not idle-exit under it.
    #[must_use]
    pub fn busy(&self) -> bool {
        lock(&self.slots).values().any(|slot| match slot {
            Slot::Starting(_) => true,
            Slot::Live(session) => session.running(),
        })
    }

    #[must_use]
    pub fn running(&self, ws: &str) -> bool {
        lock(&self.slots).get(ws).is_some_and(Slot::running)
    }

    /// The workspaces with a session running or starting.
    #[must_use]
    pub fn live(&self) -> Vec<String> {
        lock(&self.slots)
            .iter()
            .filter(|(_, slot)| slot.running())
            .map(|(ws, _)| ws.clone())
            .collect()
    }

    /// The session to read or write: the live one, or the one a start has yet to replace.
    fn session(&self, ws: &str) -> Option<Arc<Session>> {
        match lock(&self.slots).get(ws) {
            Some(Slot::Live(session)) => Some(Arc::clone(session)),
            Some(Slot::Starting(starting)) => starting.old.clone(),
            None => None,
        }
    }

    /// Starts `ws`'s agent; `false` when it already runs.
    ///
    /// # Errors
    /// The launch cannot be built or run, the agent did not load the guard hook, or it was stopped.
    pub async fn start(&self, ws: &str, fresh: bool) -> Result<bool, StartError> {
        let Some(starting) = self.claim(ws) else {
            return Ok(false);
        };
        let (host, ws) = (self.clone(), ws.to_owned());

        // its own task: a caller that goes away must not leave the slot claimed
        tokio::spawn(async move { host.launched(&ws, fresh, &starting).await }).await?
    }

    async fn launched(
        &self,
        ws: &str,
        fresh: bool,
        starting: &Starting,
    ) -> Result<bool, StartError> {
        let started = self.spawn(ws, fresh, starting).await;
        self.settle(ws, starting, started.as_ref().ok());
        (self.publish)("settings");
        started?;
        (self.publish)(&key(ws));

        Ok(true)
    }

    /// Marks `ws` as starting; `None` when it already starts or runs.
    fn claim(&self, ws: &str) -> Option<Arc<Starting>> {
        let mut slots = lock(&self.slots);
        let old = match slots.get(ws) {
            Some(Slot::Starting(_)) => return None,
            Some(Slot::Live(session)) if session.running() => return None,
            Some(Slot::Live(session)) => Some(Arc::clone(session)),
            None => None,
        };
        let starting = Arc::new(Starting {
            old,
            cancel: Notify::new(),
            done: watch::Sender::new(false),
        });
        slots.insert(ws.to_owned(), Slot::Starting(Arc::clone(&starting)));
        drop(slots);

        Some(starting)
    }

    fn settle(&self, ws: &str, starting: &Starting, session: Option<&Arc<Session>>) {
        let mut slots = lock(&self.slots);
        match session.or(starting.old.as_ref()) {
            Some(session) => slots.insert(ws.to_owned(), Slot::Live(Arc::clone(session))),
            None => slots.remove(ws),
        };
        drop(slots);
        starting.done.send_replace(true);
    }

    async fn spawn(
        &self,
        ws: &str,
        fresh: bool,
        starting: &Starting,
    ) -> Result<Arc<Session>, StartError> {
        let launch = Arc::clone(&self.launch);
        let name = ws.to_owned();
        let invocation = tokio::task::spawn_blocking(move || launch(&name, fresh))
            .await?
            .map_err(StartError::Launch)?;
        let (mut child, mut stdin, stdout) = piped(&invocation)?;
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        let mut lines = BufReader::new(stdout).lines();

        let gated = tokio::select! {
            gated = tokio::time::timeout(self.gate_wait, gate(&mut stdin, &mut lines)) => {
                gated.ok().flatten().ok_or(StartError::Unguarded)
            }
            () = starting.cancel.notified() => Err(StartError::Stopped),
        };
        let commands = match gated {
            Ok(commands) => commands,
            Err(refused) => {
                if let Some(group) = group {
                    let _gone = kill_process_group(group, Signal::KILL);
                }
                let _status = child.wait().await;

                return Err(refused);
            }
        };
        let (input, queue) = mpsc::channel(QUEUED);
        // cursors carry on from the session this one replaces
        let mut log = Log {
            dropped: starting.old.as_ref().map_or(0, |old| lock(&old.log).next()),
            ..Log::default()
        };
        if !fresh {
            let from = invocation.clone();
            // a resumed agent does not say again what was said before
            log.push(tokio::task::spawn_blocking(move || history(&from)).await?);
        }
        log.push(commands.into_iter().collect());
        let tmp = invocation
            .env
            .get("CLAUDE_CODE_TMPDIR")
            .map(PathBuf::from)
            .or_else(|| self.meta.as_ref().map(|meta| meta.join("tmp").join(ws)));
        let session = Arc::new(Session {
            cwd: invocation.cwd.clone(),
            tmp,
            tails: Mutex::default(),
            log: Mutex::new(log),
            input: Mutex::new(Some(input)),
            group,
            running: watch::Sender::new(true),
        });
        tokio::spawn(write(stdin, queue));
        tokio::spawn(read(Arc::clone(&session), lines, child, self.told(ws)));

        Ok(session)
    }

    /// # Errors
    /// No agent runs for `ws`, it is not reading, or the reply answers nothing that waits.
    pub fn command(&self, ws: &str, command: ChatCommand) -> Result<(), CommandError> {
        let session = self
            .session(ws)
            .filter(|session| session.running())
            .ok_or(CommandError::NoSession)?;
        let input = lock(&session.input)
            .clone()
            .ok_or(CommandError::NoSession)?;
        let mut log = lock(&session.log);
        // held first, so a refused write leaves the request waiting
        let room = log
            .stream
            .writes(&command)
            .then(|| input.try_reserve())
            .transpose()
            .map_err(|error| match error {
                mpsc::error::TrySendError::Full(()) => CommandError::Stuck,
                mpsc::error::TrySendError::Closed(()) => CommandError::NoSession,
            })?;
        let (line, events) = log.stream.command(command)?;
        if let Some(room) = room
            && !line.is_empty()
        {
            room.send(line);
        }
        log.push(events.clone());
        drop(log);
        // the queue may have changed with nothing said
        if events.is_empty() {
            (self.publish)(&key(ws));
        } else {
            self.told(ws).said(&session, &events, Rest::Busy);
        }

        Ok(())
    }

    /// What `ws`'s session said from the cursor `from` on; `None` when it has had none.
    #[must_use]
    pub fn events(&self, ws: &str, from: usize) -> Option<Events> {
        let session = self.session(ws)?;
        let running = session.running();
        let mut tails = lock(&session.tails).clone();
        let log = lock(&session.log);
        // a command that ended since the last read has no tail
        tails.retain(|call, _| running && log.stream.commands().any(|(id, _)| id == call));

        Some(Events {
            running,
            next: log.next(),
            queued: log.stream.queued().map(str::to_owned).collect(),
            turning: session.running() && log.stream.turning(),
            events: log.since(from),
            tails,
        })
    }

    /// Why `ws`'s running session should be left to go on.
    #[must_use]
    pub fn held(&self, ws: &str) -> Option<Held> {
        let session = self.session(ws).filter(|session| session.running())?;
        let log = lock(&session.log);
        if log.stream.waiting() {
            return Some(Held::Prompt);
        }

        if log.stream.turning() {
            return Some(Held::Turn);
        }

        log.stream.queued().next().map(|_| Held::Queued)
    }

    /// Ends `ws`'s agent, a starting one too; `false` when none ran.
    pub async fn stop(&self, ws: &str) -> bool {
        let starting = match lock(&self.slots).get(ws) {
            Some(Slot::Starting(starting)) => Some(Arc::clone(starting)),
            Some(Slot::Live(_)) | None => None,
        };
        if let Some(starting) = &starting {
            starting.cancel.notify_one();
            let mut done = starting.done.subscribe();
            let _done = done.wait_for(|done| *done).await;
        }
        let Some(session) = self.session(ws).filter(|session| session.running()) else {
            return starting.is_some();
        };
        let wait = self.stop_wait;
        // its own task, so the kill happens even if the caller goes away
        let _ended = tokio::spawn(async move { session.end(wait).await }).await;
        // asked for: after the exit, so its hooks cannot keep the turn as owed again
        if let Some(meta) = &self.meta {
            drop(ob_fs::owed::settle(meta, ws));
        }

        true
    }

    /// Ends every session, for a daemon that is leaving.
    pub async fn shutdown(&self) {
        let names: Vec<String> = lock(&self.slots).keys().cloned().collect();
        let mut stops = JoinSet::new();
        for ws in names {
            // a replacing daemon kills this one after 5 s, so the group kill must come well before
            let host = Self {
                stop_wait: LEAVING_WAIT,
                ..self.clone()
            };
            stops.spawn(async move { host.stop(&ws).await });
        }
        stops.join_all().await;
    }
}

fn key(ws: &str) -> String {
    format!("chat:{ws}")
}

/// What the conversation `--continue` picks up already said: the end of the newest transcript of the
/// launch's folder.
fn history(invocation: &AgentInvocation) -> Vec<ChatEvent> {
    let var = |name: &str| {
        invocation
            .env
            .get(name)
            .cloned()
            .or_else(|| std::env::var(name).ok())
    };

    ob_launch::transcript_dir(&var, &invocation.cwd.to_string_lossy())
        .and_then(|dir| newest_transcript(&dir))
        .and_then(|path| crate::thread_run::tail(&path).ok())
        .map_or_default(|text| claude_events(&text))
}

fn newest_transcript(dir: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .max_by_key(|path| path.metadata().and_then(|found| found.modified()).ok())
}

fn piped(invocation: &AgentInvocation) -> Result<(Child, ChildStdin, ChildStdout), StartError> {
    let failed = |why: &str| StartError::Spawn(std::io::Error::other(why.to_owned()));
    let (program, args) = invocation
        .cmd
        .split_first()
        .ok_or_else(|| failed("an empty command"))?;
    let mut command = Command::new(program);
    // an agent must not read itself as a child of the session obd was started from
    ob_spawn::scrub_command(command.as_std_mut());
    let mut child = command
        .args(args)
        .current_dir(&invocation.cwd)
        .envs(&invocation.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(StartError::Spawn)?;
    let stdin = child.stdin.take().ok_or_else(|| failed("no stdin"))?;
    let stdout = child.stdout.take().ok_or_else(|| failed("no stdout"))?;

    Ok((child, stdin, stdout))
}

async fn send(stdin: &mut ChildStdin, mut line: String) -> std::io::Result<()> {
    line.push('\n');
    stdin.write_all(line.as_bytes()).await?;
    stdin.flush().await
}

/// Whether the agent says it loaded the guard hook. Nothing else is written until it does.
/// `None` refuses the session; else the command list, when the agent gave one.
async fn gate(
    stdin: &mut ChildStdin,
    lines: &mut Lines<BufReader<ChildStdout>>,
) -> Option<Option<ChatEvent>> {
    for request in gate_requests() {
        send(stdin, request).await.ok()?;
    }
    let mut commands = None;
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(guarded) = gate_answer(&line) {
            return guarded.then_some(commands);
        }
        commands = gate_commands(&line).or(commands);
    }

    None
}

/// Ends, closing the agent's stdin, once the session drops its sender.
async fn write(mut stdin: ChildStdin, mut queue: mpsc::Receiver<String>) {
    while let Some(line) = queue.recv().await {
        if send(&mut stdin, line).await.is_err() {
            break;
        }
    }
}

/// Logs what one line of the agent's output says and tells the views.
fn hear(session: &Session, told: &Told, line: &str) {
    let input = lock(&session.input).clone();
    // reserved before hearing, so nothing leaves the queue with no room for it
    let room = input.as_ref().and_then(|input| input.try_reserve().ok());
    let mut log = lock(&session.log);
    log.stream.reading(room.is_some());
    let commands = log.stream.commands().count();
    let mut heard = log.stream.hear(line);
    let ended = log.stream.commands().count() < commands;
    // said under the lock, so no interrupt gets in ahead of what was queued
    match (heard.reply, room) {
        (Some(reply), Some(room)) => room.send(reply),
        (Some(_), None) => heard.events.push(ChatEvent::Error {
            text: "the agent is not reading; a reply was not sent".to_owned(),
        }),
        (None, _) => {}
    }
    log.push(heard.events.clone());
    drop(log);
    told.said(session, &heard.events, Rest::Busy);
    // an ended command logs nothing, yet its tail must leave the view
    if ended && heard.events.is_empty() {
        (told.publish)(&key(&told.ws));
    }
}

async fn read(
    session: Arc<Session>,
    mut lines: Lines<BufReader<ChildStdout>>,
    mut child: Child,
    told: Told,
) {
    let ending = Ending(session);
    let session = &ending.0;
    // ticks only while a command runs
    let mut tick = tokio::time::interval(TAIL_EVERY);
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut sizes = Vec::new();
    loop {
        tokio::select! {
            line = lines.next_line() => {
                let Ok(Some(line)) = line else { break };
                hear(session, &told, &line);
            }
            _ = tick.tick(), if session.has_commands() => {
                let looked = Arc::clone(session);
                let looked = tokio::task::spawn_blocking(move || {
                    crate::meter::tally("chat-tail", || looked.look())
                });
                let Ok((now, tails)) = looked.await else {
                    continue;
                };
                *lock(&session.tails) = tails;
                if now != sizes {
                    sizes = now;
                    (told.publish)(&key(&told.ws));
                }
            }
        }
    }
    let status = child.wait().await;
    let asked = lock(&session.input).take().is_none();
    let failed = !asked && !status.as_ref().is_ok_and(std::process::ExitStatus::success);
    let error = failed.then(|| {
        let why = status.map_or_else(|error| error.to_string(), |status| status.to_string());
        ChatEvent::Error {
            text: format!("the agent stopped: {why}"),
        }
    });
    let mut log = lock(&session.log);
    let mut last = log.stream.abandon();
    last.extend(error);
    log.push(last.clone());
    drop(log);
    told.said(session, &last, Rest::Done);
    drop(ending);
    (told.publish)(&key(&told.ws));
    (told.publish)("settings");
}

#[cfg(test)]
pub(crate) mod tests;
