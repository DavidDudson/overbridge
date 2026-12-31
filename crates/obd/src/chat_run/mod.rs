//! Workspace agents driven as message streams: one `claude -p` child each, over pipes. The daemon
//! owns the child and what it said, so a session outlives the window that started it.

use std::collections::BTreeMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ob_chat::{ChatCommand, ChatEvent, LiveStream, gate_answer, gate_requests};
use ob_launch::AgentInvocation;
use rustix::process::{Pid, Signal, kill_process_group};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::mpsc;

/// The most events a session holds; older ones are dropped.
const HELD: usize = 20_000;

/// How to start `ws`'s agent; `true` asks for a new conversation.
pub type Launch = Arc<dyn Fn(&str, bool) -> Result<AgentInvocation, String> + Send + Sync>;
pub type Publish = Arc<dyn Fn(&str) + Send + Sync>;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StartError {
    #[error("could not start the agent: {0}")]
    Launch(String),
    #[error("start refused: the workspace settings did not load (no guard hook)")]
    Unguarded,
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CommandError {
    #[error("no session")]
    NoSession,
    #[error(transparent)]
    Refused(#[from] ob_chat::Refused),
}

#[derive(Debug, PartialEq, Eq)]
pub struct Events {
    pub running: bool,
    /// The cursor to read from next.
    pub next: usize,
    pub events: Vec<ChatEvent>,
}

#[derive(Default)]
struct Log {
    stream: LiveStream,
    events: Vec<ChatEvent>,
    /// How many events were dropped before the first held one.
    dropped: usize,
}

impl Log {
    fn push(&mut self, events: Vec<ChatEvent>) {
        self.events.extend(events);
        let over = self.events.len().saturating_sub(HELD);
        self.events.drain(..over);
        self.dropped = self.dropped.saturating_add(over);
    }
}

struct Session {
    log: Mutex<Log>,
    /// Lines for the agent's stdin; `None` once it is asked to stop.
    input: Mutex<Option<mpsc::UnboundedSender<String>>>,
    group: Option<Pid>,
    running: Mutex<bool>,
}

impl Session {
    fn say(&self, line: String) -> bool {
        lock(&self.input)
            .as_ref()
            .is_some_and(|input| input.send(line).is_ok())
    }

    fn running(&self) -> bool {
        *lock(&self.running)
    }

    fn signal(&self, signal: Signal) {
        if let Some(group) = self.group
            && self.running()
        {
            // the group may have ended between the two
            let _gone = kill_process_group(group, signal);
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

enum Slot {
    Starting,
    Live(Arc<Session>),
}

#[derive(Clone)]
pub struct ChatHandle {
    slots: Arc<Mutex<BTreeMap<String, Slot>>>,
    launch: Launch,
    publish: Publish,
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
            gate_wait: Duration::from_secs(30),
            stop_wait: Duration::from_secs(10),
        }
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
            Slot::Starting => true,
            Slot::Live(session) => session.running(),
        })
    }

    #[must_use]
    pub fn running(&self, ws: &str) -> bool {
        match lock(&self.slots).get(ws) {
            Some(Slot::Starting) => true,
            Some(Slot::Live(session)) => session.running(),
            None => false,
        }
    }

    fn live(&self, ws: &str) -> Option<Arc<Session>> {
        match lock(&self.slots).get(ws) {
            Some(Slot::Live(session)) => Some(Arc::clone(session)),
            Some(Slot::Starting) | None => None,
        }
    }

    /// Starts `ws`'s agent; `false` when it already runs.
    ///
    /// # Errors
    /// The launch cannot be built or run, or the agent did not load the guard hook.
    pub async fn start(&self, ws: &str, fresh: bool) -> Result<bool, StartError> {
        if !self.claim(ws) {
            return Ok(false);
        }
        let started = self.spawn(ws, fresh).await;
        self.settle(ws, started.as_ref().ok());
        started?;
        (self.publish)(&key(ws));

        Ok(true)
    }

    /// Marks `ws` as starting; `false` when it already starts or runs.
    fn claim(&self, ws: &str) -> bool {
        let mut slots = lock(&self.slots);
        let taken = match slots.get(ws) {
            Some(Slot::Starting) => true,
            Some(Slot::Live(session)) => session.running(),
            None => false,
        };
        if !taken {
            slots.insert(ws.to_owned(), Slot::Starting);
        }

        !taken
    }

    fn settle(&self, ws: &str, session: Option<&Arc<Session>>) {
        let mut slots = lock(&self.slots);
        match session {
            Some(session) => slots.insert(ws.to_owned(), Slot::Live(Arc::clone(session))),
            None => slots.remove(ws),
        };
    }

    async fn spawn(&self, ws: &str, fresh: bool) -> Result<Arc<Session>, StartError> {
        let launch = Arc::clone(&self.launch);
        let name = ws.to_owned();
        let invocation = tokio::task::spawn_blocking(move || launch(&name, fresh))
            .await
            .map_err(|error| StartError::Launch(error.to_string()))?
            .map_err(StartError::Launch)?;
        let (mut child, mut stdin, stdout) = piped(&invocation)?;
        let group = child
            .id()
            .and_then(|id| i32::try_from(id).ok())
            .and_then(Pid::from_raw);
        let mut lines = BufReader::new(stdout).lines();

        let gated = tokio::time::timeout(self.gate_wait, gate(&mut stdin, &mut lines))
            .await
            .unwrap_or(false);
        if !gated {
            if let Some(group) = group {
                let _gone = kill_process_group(group, Signal::KILL);
            }
            let _status = child.wait().await;

            return Err(StartError::Unguarded);
        }
        let (input, queue) = mpsc::unbounded_channel();
        let session = Arc::new(Session {
            log: Mutex::default(),
            input: Mutex::new(Some(input)),
            group,
            running: Mutex::new(true),
        });
        tokio::spawn(write(stdin, queue));
        tokio::spawn(read(
            Arc::clone(&session),
            lines,
            child,
            Arc::clone(&self.publish),
            key(ws),
        ));

        Ok(session)
    }

    /// # Errors
    /// No agent runs for `ws`, or the reply answers nothing that waits.
    pub fn command(&self, ws: &str, command: ChatCommand) -> Result<(), CommandError> {
        let session = self
            .live(ws)
            .filter(|session| session.running())
            .ok_or(CommandError::NoSession)?;
        let mut log = lock(&session.log);
        let (line, events) = log.stream.command(command)?;
        if !session.say(line) {
            return Err(CommandError::NoSession);
        }
        let changed = !events.is_empty();
        log.push(events);
        drop(log);
        if changed {
            (self.publish)(&key(ws));
        }

        Ok(())
    }

    /// What `ws`'s session said from the cursor `from` on; `None` when it has had none.
    #[must_use]
    pub fn events(&self, ws: &str, from: usize) -> Option<Events> {
        let session = self.live(ws)?;
        let log = lock(&session.log);

        Some(Events {
            running: session.running(),
            next: log.dropped.saturating_add(log.events.len()),
            events: log
                .events
                .iter()
                .skip(from.saturating_sub(log.dropped))
                .cloned()
                .collect(),
        })
    }

    /// Closes the agent's input and kills what has not left in time; `false` when none runs.
    pub async fn stop(&self, ws: &str) -> bool {
        let Some(session) = self.live(ws).filter(|session| session.running()) else {
            return false;
        };
        lock(&session.input).take();
        let left = async {
            while session.running() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        if tokio::time::timeout(self.stop_wait, left).await.is_err() {
            session.signal(Signal::KILL);
        }

        true
    }
}

fn key(ws: &str) -> String {
    format!("chat:{ws}")
}

fn piped(invocation: &AgentInvocation) -> Result<(Child, ChildStdin, ChildStdout), StartError> {
    let failed = |why: &str| StartError::Launch(why.to_owned());
    let (program, args) = invocation
        .cmd
        .split_first()
        .ok_or_else(|| failed("an empty command"))?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(&invocation.cwd)
        .envs(&invocation.env)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| StartError::Launch(error.to_string()))?;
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
async fn gate(stdin: &mut ChildStdin, lines: &mut Lines<BufReader<ChildStdout>>) -> bool {
    for request in gate_requests() {
        if send(stdin, request).await.is_err() {
            return false;
        }
    }
    while let Ok(Some(line)) = lines.next_line().await {
        if let Some(guarded) = gate_answer(&line) {
            return guarded;
        }
    }

    false
}

/// Ends, closing the agent's stdin, once the session drops its sender.
async fn write(mut stdin: ChildStdin, mut queue: mpsc::UnboundedReceiver<String>) {
    while let Some(line) = queue.recv().await {
        if send(&mut stdin, line).await.is_err() {
            break;
        }
    }
}

async fn read(
    session: Arc<Session>,
    mut lines: Lines<BufReader<ChildStdout>>,
    mut child: Child,
    publish: Publish,
    key: String,
) {
    while let Ok(Some(line)) = lines.next_line().await {
        let mut log = lock(&session.log);
        let heard = log.stream.hear(&line);
        let changed = !heard.events.is_empty();
        log.push(heard.events);
        drop(log);
        if let Some(reply) = heard.reply {
            session.say(reply);
        }
        if changed {
            publish(&key);
        }
    }
    let status = child.wait().await;
    let asked = lock(&session.input).take().is_none();
    let failed = !asked && !status.as_ref().is_ok_and(std::process::ExitStatus::success);
    if failed {
        let why = status.map_or_else(|error| error.to_string(), |status| status.to_string());
        lock(&session.log).push(vec![ChatEvent::Error {
            text: format!("the agent stopped: {why}"),
        }]);
    }
    *lock(&session.running) = false;
    publish(&key);
}

#[cfg(test)]
mod tests;
