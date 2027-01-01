//! The agent session host inside obd.
//!
//! `/session/*` is answered from an [`ob_pty::Host`] whose sessions outlive every client, with the
//! supervisor that restarts a supervised agent. Agent state is never written here: it stays
//! hook-driven, so every view reads the same files whoever hosts the terminal. The one exception: a stop someone
//! asked for settles what the turn owed (`ob_fs::owed`), which no hook can tell from a kill.
//!
//! A supervised session records `<meta>/agent/<ws>.launcher.json` with the agent's pid as both fields. `overbridge stop`
//! then signals the agent itself, which the policy reads as "stay stopped", and `overbridge relaunch` leaves a request file and
//! signals it, which the supervisor reads first. A signal sent through `/session/<id>/signal` is a stop too, such as
//! a closed pane's. Nothing ever signals obd.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use hyper::body::{Body, Frame};
use ob_fs::SystemPace;
use ob_inbox::Notice;
use ob_inbox::store::push;
use ob_launch::Supervised;
use ob_proc::model::ProcInfo;
use ob_proto::gui::Restore;
use ob_proto::identity::{BuildId, should_replace};
use ob_proto::state::Workspace;
use ob_pty::holder::Listed;
use ob_pty::policy::{AfterExit, ExitFacts, after_agent_exit, launch_args, restart_after};
use ob_pty::supervise::{
    Launcher, RelaunchRequest, SessionMode, clear_launcher, now_ms, relaunch_extra,
    take_relaunch_request, write_launcher,
};
use ob_pty::{Event, ExitInfo, Host, NativePty, Session, Signal, Spawned, error};
use ob_ws::LaunchRole;
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, mpsc, watch};

use crate::handler::Reply;
use crate::session_route::{
    Call, ResizeBody, SignalBody, SignalName, SpawnBody, Supervise, TAG_EXIT, TAG_OUTPUT,
    exit_json, frame, status_of,
};

/// How often a supervisor looks at its agent.
const POLL: Duration = Duration::from_millis(100);
/// How long a start that threw (no process) waits before the next try (`SPAWN_RETRY_MS`).
const SPAWN_RETRY: Duration = Duration::from_secs(2);
/// How long a relaunch waits for the agent to exit on SIGTERM before it sends SIGKILL
/// (`RELAUNCH_KILL_MS`).
const RELAUNCH_KILL: Duration = Duration::from_secs(10);
/// How often the socket wire looks at its idle state; with no exit time it only keeps the watch thread parked.
const WIRE_IDLE_CHECK: Duration = Duration::from_secs(3600);
/// What `ob_pty::agent_id` puts before a workspace's name.
const AGENT_PREFIX: &str = "agent-";
/// Frames an attach stream may hold before the client counts as gone.
const BACKLOG: usize = 256;
/// Quick exits in a row from which a restart is a warning.
const LOOPING_STREAK: u32 = 5;

/// What `Core` holds once obd hosts sessions.
#[derive(Clone)]
pub struct SessionHandle {
    host: Arc<Host>,
    supervised: Arc<Mutex<BTreeSet<String>>>,
    /// Supervised sessions a client asked to stop: they stay down however the agent exits.
    stopping: Arc<Mutex<BTreeSet<String>>>,
    /// The meta folder and workspace of each supervised session, to settle what its turn owes on an asked stop.
    owed: Arc<Mutex<BTreeMap<String, (PathBuf, String)>>>,
    /// Where the holders and the supervision records live; none when the terminals are obd's own children.
    holders: Option<PathBuf>,
    /// Reads the workspace's launch settings again before a relaunch.
    rebuild: Option<Rebuild>,
    /// This daemon's build; a holder older than it is relaunched.
    build: Option<BuildId>,
    /// Some while the holders of a previous obd are being taken over.
    restore: Arc<watch::Sender<Option<Restore>>>,
    /// Counts the parks. A supervisor started before the last one leaves its session alone.
    parks: Arc<AtomicU64>,
    /// One park or resume at a time.
    turn: Arc<Semaphore>,
}

/// The parts of a supervised start that the launch settings decide, for one workspace.
pub type Rebuild =
    Arc<dyn Fn(&str, LaunchRole) -> Result<Supervised, ob_launch::Failure> + Send + Sync>;

impl std::fmt::Debug for SessionHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("SessionHandle").finish_non_exhaustive()
    }
}

impl SessionHandle {
    #[must_use]
    pub fn new(host: Host) -> Self {
        Self {
            host: Arc::new(host),
            supervised: Arc::default(),
            stopping: Arc::default(),
            owed: Arc::default(),
            holders: None,
            rebuild: None,
            build: None,
            restore: Arc::default(),
            parks: Arc::default(),
            turn: Arc::new(Semaphore::new(1)),
        }
    }

    /// A supervisor holds this session, also between two starts of its agent.
    pub(crate) fn watched(&self, id: &str) -> bool {
        self.supervised.lock().is_ok_and(|held| held.contains(id))
    }

    /// An agent that handles the signal exits with a code, so the exit alone does not show the stop was asked for.
    fn ask_to_stop(&self, id: &str) {
        if self.watched(id)
            && let Ok(mut text) = self.stopping.lock()
        {
            text.insert(id.to_owned());
        }
        // before the signal: the exit hooks keep what a turn owes unless it is already settled
        if let Ok(held) = self.owed.lock()
            && let Some((meta, ws)) = held.get(id)
        {
            drop(ob_fs::owed::settle(meta, ws));
        }
    }

    fn supervising(&self, id: &str, sup: &Supervise) {
        if let Ok(mut held) = self.owed.lock() {
            held.insert(id.to_owned(), (sup.meta.clone(), sup.ws.clone()));
        }
        if let Ok(mut text) = self.supervised.lock() {
            text.insert(id.to_owned());
        }
    }

    fn asked_to_stop(&self, id: &str) -> bool {
        self.stopping.lock().is_ok_and(|held| held.contains(id))
    }

    fn forget_stop(&self, id: &str) {
        if let Ok(mut text) = self.stopping.lock() {
            text.remove(id);
        }
    }

    /// Build a relaunched agent's argv and launch env again with `rebuild`.
    #[must_use]
    pub fn with_rebuild(mut self, rebuild: Rebuild) -> Self {
        self.rebuild = Some(rebuild);

        self
    }

    /// Relaunch the terminals a holder of an older build than `build` keeps.
    #[must_use]
    pub fn with_build(mut self, build: BuildId) -> Self {
        self.build = Some(build);

        self
    }

    /// The host on terminals held by detached holders under `meta`, so a restart of obd leaves the agents running; run
    /// [`SessionHandle::adopt_held`] once the handle is installed.
    #[must_use]
    pub fn holding(meta: &Path, scrollback: usize, exe: PathBuf) -> Self {
        let dir = crate::holder_run::holders_dir(meta);
        let backend = ob_pty::holder::Holders::new(
            &dir,
            scrollback,
            Box::new(crate::holder_run::ProcessLaunch { exe }),
        );
        let mut handle = Self::new(Host::new(Box::new(backend), scrollback));
        handle.holders = Some(dir);

        handle
    }

    /// End every attach stream, so a stopping daemon does not wait on them; the agents keep running.
    pub fn detach_all(&self) {
        self.host.detach_all();
    }

    /// Take over the holders a previous obd left running, and supervise again the agents that were supervised. Returns how many.
    #[must_use]
    pub fn adopt_held(&self) -> usize {
        let held = self.begin_restore();

        self.restore_held(&held, || {})
    }

    /// Lists the holders to take over and marks the host restoring. Call it before anything is served: until
    /// [`SessionHandle::restore_held`] ends, session requests wait, so none starts a second agent beside a held one.
    #[must_use]
    pub fn begin_restore(&self) -> Vec<Listed> {
        let Some(dir) = self.holders.as_deref() else {
            return Vec::new();
        };
        let mut held = ob_pty::holder::listed(dir);
        held.sort_by(|left, right| left.id().cmp(right.id()));
        if !held.is_empty() {
            self.restore.send_replace(Some(progress(&held, 0)));
        }

        held
    }

    /// Take over `held` one by one, calling `step` after each change of the progress. Returns how many were taken. Blocks.
    pub fn restore_held(&self, held: &[Listed], step: impl Fn()) -> usize {
        let Some(dir) = self.holders.as_deref() else {
            return 0;
        };
        let mut taken = 0_usize;
        for (index, holder) in held.iter().enumerate() {
            if self.restore_one(dir, holder) {
                taken = taken.saturating_add(1);
            }
            let next = index.saturating_add(1);
            self.restore
                .send_replace((next < held.len()).then(|| progress(held, next)));
            step();
        }

        taken
    }

    fn restore_one(&self, dir: &Path, holder: &Listed) -> bool {
        // read before the adopt: a holder that has left takes its record with it
        let stale = self.stale(dir, holder);
        let taken = ob_pty::holder::adopt(dir, holder)
            .is_some_and(|spawned| self.take_over(dir, holder.id(), spawned));
        if taken && stale {
            self.replace(dir, holder.id());
        }

        taken
    }

    /// How far the take-over is; none once it has ended.
    #[must_use]
    pub fn restoring(&self) -> Option<Restore> {
        self.restore.borrow().clone()
    }

    /// Waits until every held session is taken over.
    pub async fn restored(&self) {
        let mut changes = self.restore.subscribe();
        // the sender lives in `self`, so the wait cannot fail
        drop(changes.wait_for(Option::is_none).await);
    }

    fn take_over(&self, dir: &Path, id: &str, spawned: Spawned) -> bool {
        if let Err(err) = self.host.adopt(id, spawned) {
            tracing::warn!(session = %id, error = %err, "a running agent was not taken over");
            return false;
        }
        let Some(body) = crate::holder_run::read_body(dir, id) else {
            return true;
        };
        if let Some(sup) = body.supervise.clone() {
            self.supervising(id, &sup);
            tokio::spawn(supervise(self.clone(), body, sup, self.parks()));
        }

        true
    }

    /// Whether `holder` runs an older build; one that recorded none predates the record.
    fn stale(&self, dir: &Path, holder: &Listed) -> bool {
        self.build.as_ref().is_some_and(|own| {
            crate::holder_run::build_of(dir, holder.stem())
                .is_none_or(|held| should_replace(own, &held))
        })
    }

    /// Put a taken-over session of an older build on this one: an agent once its turn is over, an unsupervised
    /// terminal at once unless it runs something.
    fn replace(&self, dir: &Path, id: &str) {
        let Some(sup) = crate::holder_run::read_body(dir, id).and_then(|body| body.supervise)
        else {
            return self.end_idle(id);
        };
        if ob_pty::supervise::relaunch_request_path(&sup.meta, &sup.ws).exists() {
            return;
        }
        let request = RelaunchRequest {
            session: SessionMode::Continue,
            prompt: String::new(),
            requested_at_ms: now_ms(),
            when_idle: true,
        };
        if let Err(err) = ob_pty::supervise::write_relaunch_request(&sup.meta, &sup.ws, &request) {
            tracing::warn!(session = %id, error = %err, "the agent stays on its old build");
        }
    }

    /// Kill terminal `id` when it is a shell at its prompt, and drop it, so the next open starts a new one. Anything
    /// else may hold work, as an editor does. Blocks: it runs before the take-over ends, so no window attaches to it.
    fn end_idle(&self, id: &str) {
        let Ok(session) = self.host.get(id) else {
            return;
        };
        let (Some(pid), Ok(runtime)) = (session.pid(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        // its own thread, which may block on the runtime wherever this is called from
        let idle = std::thread::scope(|scope| {
            scope
                .spawn(|| runtime.block_on(ob_proc::read::Procs::system().list_default()))
                .join()
        })
        .is_ok_and(|procs| procs.is_some_and(|procs| idle_shell(&procs, pid)));
        let events = session.attach().events;
        if !idle || session.signal(Signal::Kill).is_err() {
            return;
        }
        while events
            .recv_timeout(PARK_WAIT)
            .is_ok_and(|event| !matches!(event, Event::Exit(_)))
        {}
        self.clear(id);
    }

    /// The process of every running session.
    pub(crate) fn pids(&self) -> Vec<u32> {
        self.host
            .list()
            .into_iter()
            .filter(|session| session.exit.is_none())
            .filter_map(|session| session.pid)
            .collect()
    }

    /// Stop every session, keeping how each supervised one started so [`SessionHandle::resume_parked`] brings it
    /// back. No turn is settled: what an agent still owes is resumed with it. Nothing is resumed while the
    /// returned permit is held, and nothing starts until [`SessionHandle::reopen`].
    ///
    /// # Errors
    ///
    /// Returns [`Unsaved`], with every session left running, when a record could not be kept.
    pub async fn park_all(&self) -> Result<Option<OwnedSemaphorePermit>, Unsaved> {
        let turn = Arc::clone(&self.turn).acquire_owned().await.ok();
        let ids: Vec<String> = self
            .supervised
            .lock()
            .map_or_default(|held| held.iter().cloned().collect());
        self.host.refuse_starts(true);
        if !self.keep_parked(&ids) {
            self.reopen();
            return Err(Unsaved);
        }
        self.parks.fetch_add(1, Ordering::SeqCst);
        for id in &ids {
            self.forget(id);
        }
        for signal in [Signal::Term, Signal::Kill] {
            self.host.stop_all(signal);
            if tokio::time::timeout(PARK_WAIT, self.quiet()).await.is_ok() {
                break;
            }
        }

        Ok(turn)
    }

    /// Record how each of `ids` starts, for a resume; one asked to stop stays down. `false`, keeping none, when one
    /// record cannot be written.
    fn keep_parked(&self, ids: &[String]) -> bool {
        let Some(dir) = &self.holders else {
            return true;
        };
        let saved = ids
            .iter()
            .filter(|id| !self.asked_to_stop(id))
            .filter_map(|id| crate::holder_run::read_body(dir, id))
            .all(|body| crate::holder_run::write_body(&parked_dir(dir), &body));
        if !saved {
            for id in ids {
                crate::holder_run::remove_body(&parked_dir(dir), id);
            }
        }

        saved
    }

    /// Allow starts again, after a park that did not end in a close.
    pub fn reopen(&self) {
        self.host.refuse_starts(false);
    }

    fn parks(&self) -> u64 {
        self.parks.load(Ordering::SeqCst)
    }

    /// Drop what is kept to supervise session `id`.
    fn forget(&self, id: &str) {
        self.forget_stop(id);
        if let Ok(mut text) = self.supervised.lock() {
            text.remove(id);
        }
        if let Some(dir) = &self.holders {
            crate::holder_run::remove_body(dir, id);
        }
    }

    /// Leave every parked agent to the next daemon.
    pub fn leave_parked(&self) {
        self.turn.close();
    }

    /// Returns once no session runs.
    async fn quiet(&self) {
        while self.host.busy() {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// The sessions [`SessionHandle::park_all`] stopped that have not come back.
    #[must_use]
    pub fn parked(&self) -> Vec<String> {
        let Some(entries) = self
            .holders
            .as_deref()
            .and_then(|dir| std::fs::read_dir(parked_dir(dir)).ok())
        else {
            return Vec::new();
        };

        entries
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.strip_suffix(".body").map(str::to_owned)
            })
            .collect()
    }

    /// Start agent `id` again on its conversation, if it is parked. Its record goes once it runs, or can never.
    ///
    /// # Errors
    ///
    /// Returns why nothing may start `id` here: the parked agents are left to the next daemon, or this one did not
    /// come back and is still parked.
    pub async fn resume(&self, id: &str) -> Result<(), &'static str> {
        let Some(dir) = self.holders.as_deref().map(parked_dir) else {
            return Ok(());
        };
        let Ok(_turn) = self.turn.acquire().await else {
            return Err("the server is closing");
        };
        let Some(mut body) = crate::holder_run::read_body(&dir, id) else {
            return Ok(());
        };
        let Some(mut sup) = body.supervise.clone() else {
            return Ok(());
        };
        if !self.running(id) && !kept_down(&sup.meta, &sup.ws) && Path::new(&body.cwd).is_dir() {
            self.clear(id);
            refresh(self, &mut body, &mut sup).await;
            sup.extra = vec![ob_pty::policy::CONTINUE_FLAG.to_owned()];
            body.supervise = Some(sup);
            let reply = start(self, &body);
            if reply.status != 200 {
                tracing::warn!(session = %id, reply = %reply.body, "the agent did not come back");
                return Err("the parked agent did not come back");
            }
        }
        crate::holder_run::remove_body(&dir, id);

        Ok(())
    }

    /// Whether session `id` exists and still runs.
    #[must_use]
    pub fn running(&self, id: &str) -> bool {
        self.host.get(id).is_ok_and(|session| session.running())
    }

    /// Stops the agent of session `id` and its supervisor, as a person's stop does; `false` when it is
    /// still there after `wait` twice over, the second time after a kill.
    pub(crate) async fn end_agent(&self, id: &str, wait: Duration) -> bool {
        for signal in [Signal::Term, Signal::Kill] {
            // marked first: the supervisor may see the exit before the signal returns
            self.ask_to_stop(id);
            if let Ok(session) = self.host.get(id) {
                // it may have exited between the two
                drop(session.signal(signal));
            }
            if tokio::time::timeout(wait, self.gone(id)).await.is_ok() {
                return true;
            }
        }

        false
    }

    /// Returns once neither session `id` nor its supervisor is there.
    async fn gone(&self, id: &str) {
        while self.running(id) || self.watched(id) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Ends session `id` that has exited, so its id can start again.
    pub fn clear(&self, id: &str) {
        drop(self.host.reap(id));
    }

    /// The host on real pseudo-terminals, with the default scrollback.
    #[must_use]
    pub fn native() -> Self {
        Self::native_with(ob_pty::settings::DEFAULT_SCROLLBACK)
    }

    /// The host on real pseudo-terminals, each session keeping `scrollback` bytes (`pty.scrollback-kib`).
    #[must_use]
    pub fn native_with(scrollback: usize) -> Self {
        Self::new(Host::new(Box::new(NativePty), scrollback))
    }

    /// Serve the host's socket wire (what the GUI terminal speaks) on `sock`, over the same sessions the `/session` routes serve, so
    /// every frontend of a workspace attaches to one agent session. The listener thread lives as long as the daemon.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the socket cannot be bound or its thread started.
    pub fn serve_wire(&self, sock: &Path) -> std::io::Result<()> {
        let listener = ob_pty::daemon::bind(sock)?;
        let (host, sock) = (Arc::clone(&self.host), sock.to_path_buf());
        let idle = ob_pty::daemon::Idle {
            check: WIRE_IDLE_CHECK,
            exit_after: Duration::MAX,
        };
        std::thread::Builder::new()
            .name("obd-session-wire".into())
            .spawn(move || drop(ob_pty::daemon::run(&listener, &sock, &host, idle)))?;

        Ok(())
    }

    /// Whether any session runs or is being supervised: the daemon must not idle-exit under it.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.restoring().is_some()
            || self.host.busy()
            || self.supervised.lock().is_ok_and(|text| !text.is_empty())
    }

    /// Ask every session to stop (the daemon is going away on purpose).
    pub fn stop_all(&self) {
        self.host.stop_all(Signal::Term);
    }
}

/// A park record that could not be written.
#[derive(Debug, Clone, Copy)]
pub struct Unsaved;

/// How long a parked session has to exit on each signal.
const PARK_WAIT: Duration = Duration::from_secs(5);

fn parked_dir(holders: &Path) -> PathBuf {
    holders.join("parked")
}

const SHELLS: [&str; 7] = ["sh", "bash", "zsh", "fish", "dash", "ksh", "nu"];

/// Whether `pid` is a shell that runs no script and no child.
fn idle_shell(procs: &[ProcInfo], pid: u32) -> bool {
    let shell = procs
        .iter()
        .find(|proc| proc.pid == pid)
        .is_some_and(|proc| {
            let mut args = proc.command.split_whitespace();
            let name = args
                .next()
                .and_then(|path| Path::new(path).file_name()?.to_str())
                .map(|name| name.trim_start_matches('-'));

            name.is_some_and(|name| SHELLS.contains(&name)) && args.all(|arg| arg.starts_with('-'))
        });

    // a busy one runs a loop of builtins; `ps` gives no state
    let resting = procs
        .iter()
        .filter(|proc| proc.pid == pid)
        .filter_map(|proc| proc.proc_state.as_ref())
        .all(|(state, _)| state.starts_with('S'));

    shell && resting && !procs.iter().any(|proc| proc.ppid == pid)
}

/// The progress with the first `done` of `held` taken over. Only agent sessions count.
fn progress(held: &[Listed], done: usize) -> Restore {
    let agents = |from: &[Listed]| -> Vec<String> {
        from.iter()
            .filter_map(|holder| holder.id().strip_prefix(AGENT_PREFIX))
            .map(str::to_owned)
            .collect()
    };
    let total = agents(held).len();
    let pending = agents(held.get(done..).unwrap_or_default());

    Restore {
        done: u64::try_from(total.saturating_sub(pending.len())).unwrap_or_default(),
        total: u64::try_from(total).unwrap_or_default(),
        current: pending.first().cloned(),
        pending,
    }
}

/// What the supervisor does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    Stop,
    Start {
        extra: Vec<String>,
        streak: u32,
        delay: Duration,
    },
}

/// The step after an exit: a relaunch request wins, else the restart policy. `first` is the first start's own arguments.
#[must_use]
pub(crate) fn next_step(
    request: Option<&RelaunchRequest>,
    facts: &ExitFacts,
    first: &[String],
    can_resume: bool,
) -> Next {
    if let Some(reply) = request {
        return Next::Start {
            extra: launch_args(&relaunch_extra(reply), can_resume, first),
            streak: 0,
            delay: Duration::ZERO,
        };
    }
    match after_agent_exit(facts) {
        AfterExit::Stop => Next::Stop,
        AfterExit::Restart {
            streak,
            delay,
            args,
        } => Next::Start {
            extra: launch_args(&args, can_resume, first),
            streak,
            delay,
        },
    }
}

fn kept_down(meta: &Path, ws: &str) -> bool {
    stored(meta, ws).is_some_and(|workspace| {
        workspace.iceboxed.is_some()
            || ob_sweep::is_removing(&workspace, now_ms(), |pid| {
                u32::try_from(pid).is_ok_and(ob_fs::liveness::pid_alive)
            })
    })
}

/// Whether `ws` is paused: only a thaw starts its agent again.
pub(crate) fn iceboxed(meta: &Path, ws: &str) -> bool {
    stored(meta, ws).is_some_and(|workspace| workspace.iceboxed.is_some())
}

fn stored(meta: &Path, ws: &str) -> Option<Workspace> {
    crate::state_read::typed(meta).and_then(|state| state.workspaces.get(ws).cloned())
}

/// How a message names a held workspace's state, as in `<ws> is paused`.
pub(crate) fn held_phrase(meta: &Path, ws: &str) -> &'static str {
    stored(meta, ws).map_or("iceboxed", |workspace| {
        workspace.held_phrase(|armada| ob_fs::armada_items(meta, armada))
    })
}

/// Whether the user closed the session on purpose: the agent record says `end` for `prompt_input_exit`.
#[must_use]
pub fn ended_for_good(meta: &Path, ws: &str) -> bool {
    let file = meta.join("agent").join(format!("{ws}.json"));
    let Some(record) = std::fs::read_to_string(file)
        .ok()
        .and_then(|time| serde_json::from_str::<Value>(&time).ok())
    else {
        return false;
    };

    record.get("state").and_then(Value::as_str) == Some("end")
        && record.get("reason").and_then(Value::as_str) == Some("prompt_input_exit")
}

/// Whether a fresh, well-formed relaunch request waits. A stale or malformed file is removed, never obeyed: it would end a
/// healthy agent and then read as a stop.
fn request_pending(meta: &Path, ws: &str) -> bool {
    let file = ob_pty::supervise::relaunch_request_path(meta, ws);
    let Ok(text) = std::fs::read_to_string(&file) else {
        return false;
    };
    let request = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|raw| ob_pty::supervise::parse_relaunch_request(&raw, now_ms()));
    let Some(request) = request else {
        drop(std::fs::remove_file(&file));

        return false;
    };

    !request.when_idle || resting(meta, ws)
}

/// What a restart needs: the agent's extra arguments, the streak it carries and how long to wait first.
struct Restart {
    extra: Vec<String>,
    streak: u32,
    delay: Duration,
}

/// Where a restart ended: the streak it carries and when the agent last started.
struct Restarted {
    streak: u32,
    started: Instant,
}

/// End the agent the way the TS supervisor's handler did: terminate, and kill what is left after a grace.
fn answer_relaunch(session: &Session, asked: &mut Option<Instant>) {
    match *asked {
        None => {
            drop(session.signal(Signal::Term));
            *asked = Some(Instant::now());
        }
        Some(at) if at.elapsed() >= RELAUNCH_KILL => {
            drop(session.signal(Signal::Kill));
        }
        Some(_) => {}
    }
}

/// Wait until the agent exits, ending it when a relaunch is requested; whether it was ended for one.
async fn wait_for_exit(session: &Session, sup: &Supervise) -> bool {
    let mut asked: Option<Instant> = None;
    while session.running() {
        tokio::time::sleep(POLL).await;
        if request_pending(&sup.meta, &sup.ws) {
            answer_relaunch(session, &mut asked);
        }
    }

    asked.is_some()
}

/// Whether a turn is over, as far as the hook recorded it. No record is not rest: a long call's `busy` goes stale.
fn resting(meta: &Path, ws: &str) -> bool {
    let now = Duration::from_millis(now_ms()).as_secs_f64() * 1000.0;

    ob_ws::turn_over(meta, ws, now, &|pid| ob_fs::liveness::pid_alive(pid))
}

/// Record the agent's pid so `overbridge stop` and `relaunch` can find it.
fn record_mods(sup: &Supervise) {
    if let Some(root) = sup.meta.parent() {
        crate::mods_view::record_start(root, &sup.ws);
    }
}

fn record_launcher(sup: &Supervise, id: &str, child: u32) {
    if let Err(err) = write_launcher(&sup.meta, &sup.ws, Launcher { pid: child, child }) {
        tracing::warn!(session = %id, error = %err, "could not record the launcher; stop and relaunch cannot find the agent");
    }
}

/// Start the agent again, retrying until a start succeeds. `None` when another session already holds the id.
async fn respawn(
    handle: &SessionHandle,
    body: &SpawnBody,
    sup: &Supervise,
    born: u64,
    mut restart: Restart,
) -> Option<Restarted> {
    let id = &body.id;
    loop {
        tokio::time::sleep(restart.delay).await;
        if !handle.supervised.lock().is_ok_and(|text| text.contains(id))
            || handle.parks() != born
            || handle.asked_to_stop(id)
            || kept_down(&sup.meta, &sup.ws)
        {
            // stopped or removed while the agent waited to start again
            return None;
        }
        let started = Instant::now();
        let mut spec = body.spec();
        spec.argv = sup.argv(&restart.extra);
        match handle.host.restart(id, &spec, body.size()) {
            Ok(session) => {
                // a stop sent since the check above went to the old session
                if handle.asked_to_stop(id) {
                    drop(session.signal(Signal::Term));
                }
                record_mods(sup);
                return Some(Restarted {
                    streak: restart.streak,
                    started,
                });
            }
            // running already, or retired with its workspace: nothing to start
            Err(error::Failure::Exists(_) | error::Failure::Unknown(_)) => return None,
            Err(err) => {
                let failed = restart_after(started.elapsed(), restart.streak);
                restart.streak = failed.streak;
                restart.delay = failed.delay.max(SPAWN_RETRY);
                restart.extra.clone_from(&sup.extra);
                tracing::warn!(session = %id, error = %err, "the agent did not start; trying again");
            }
        }
    }
}

const NOT_APPLIED: &str = "The model or effort change is stored but not applied because the launch settings could not be read. Run it again.";

/// How long reading the launch settings again may take.
const REBUILD_LIMIT: Duration = Duration::from_secs(30);

/// What a variable holds when no launch layer sets it.
fn launch_default(name: &str) -> Option<(String, String)> {
    match name {
        ob_ws::CODE_MODE_ENV => Some(ob_ws::code_mode_default(None)),
        "FORCE_HYPERLINK" => Some((name.to_owned(), "1".to_owned())),
        _ => None,
    }
}

/// Take the launch settings as they are now into `sup` and `body`; on a fault both stay, so the agent still comes back.
async fn refresh(handle: &SessionHandle, body: &mut SpawnBody, sup: &mut Supervise) -> bool {
    let Some(rebuild) = handle.rebuild.clone() else {
        return true;
    };
    let ws = sup.ws.clone();
    let role = if sup.check_wake {
        LaunchRole::CheckWake
    } else {
        LaunchRole::Implementer
    };
    let built = tokio::task::spawn_blocking(move || rebuild(&ws, role));
    let why = match tokio::time::timeout(REBUILD_LIMIT, built).await {
        Ok(Ok(Ok(now))) => {
            sup.head = now.head;
            sup.tail = now.tail;
            for name in &sup.launch_env {
                body.env.remove(name);
                // the launch env that set it is gone, so the default is back
                body.env.extend(launch_default(name));
            }
            sup.launch_env = now.env.keys().cloned().collect();
            body.env.extend(now.env);
            body.supervise = Some(sup.clone());
            if let Some(dir) = &handle.holders {
                crate::holder_run::write_body(dir, body);
            }

            return true;
        }
        Ok(Ok(Err(why))) => why.to_string(),
        Ok(Err(err)) => err.to_string(),
        Err(late) => late.to_string(),
    };

    tracing::warn!(session = %body.id, error = %why, "could not read the launch settings; keeping the last ones");

    false
}

/// Take the current launch settings for `request`, telling the workspace when its waiting change could not be read.
async fn apply_request(
    handle: &SessionHandle,
    body: &mut SpawnBody,
    sup: &mut Supervise,
    request: &RelaunchRequest,
) {
    if refresh(handle, body, sup).await {
        return;
    }
    // the orchestrator goes back to the setting its old argv runs on
    if sup.fresh {
        undo(&sup.meta, UNBUILT).await;
        return;
    }
    if request.when_idle
        && push(&sup.meta, &sup.ws, Notice::Info, NOT_APPLIED, &SystemPace).is_none()
    {
        tracing::warn!(session = %body.id, "could not tell the workspace its change was not applied");
    }
}

/// A restart that ends sooner than this did not work.
const HOLDS_AFTER: Duration = Duration::from_secs(15);

const UNDONE: &str =
    "The orchestrator exited at once on the new model or effort, so the previous setting is back.";

const UNBUILT: &str = "The orchestrator's launch could not be built on the new model or effort, so the previous setting is back.";

/// Put back the orchestrator's setting from before the change; whether there was one.
async fn undo(meta: &Path, why: &'static str) -> bool {
    let meta = meta.to_path_buf();
    // the state lock is waited for on a blocking thread
    let undone = tokio::task::spawn_blocking(move || {
        ob_launch::change_orchestrator(&meta, |held| held.reverted(why))
            .inspect_err(
                |err| tracing::warn!(error = %err, "could not undo the orchestrator's change"),
            )
            .unwrap_or(false)
    });

    undone.await.unwrap_or(false)
}

/// The start that resumes the conversation on the setting just put back.
async fn undone(handle: &SessionHandle, body: &mut SpawnBody, sup: &mut Supervise) -> Restart {
    refresh(handle, body, sup).await;

    Restart {
        extra: vec![ob_pty::policy::CONTINUE_FLAG.to_owned()],
        streak: 0,
        delay: Duration::ZERO,
    }
}

/// How the agent that just ended got there.
struct Exited {
    facts: ExitFacts,
    /// It ended by itself, for good.
    stopped: bool,
    /// The session that ended was started by a relaunch request.
    relaunched: bool,
}

/// The start on the previous choice, when the one a change asked for did not hold.
async fn undone_after(
    handle: &SessionHandle,
    body: &mut SpawnBody,
    sup: &mut Supervise,
    exited: &Exited,
) -> Option<Restart> {
    let failed = exited.relaunched && !exited.stopped && exited.facts.elapsed < HOLDS_AFTER;
    if !(failed && undo(&sup.meta, UNDONE).await) {
        return None;
    }

    Some(undone(handle, body, sup).await)
}

/// The start that follows, if any.
async fn next_restart(
    handle: &SessionHandle,
    body: &mut SpawnBody,
    sup: &mut Supervise,
    request: Option<&RelaunchRequest>,
    exited: &Exited,
) -> Option<Restart> {
    let afresh = sup.fresh && request.is_none();
    if afresh && let Some(back) = undone_after(handle, body, sup, exited).await {
        return Some(back);
    }

    match next_step(request, &exited.facts, &sup.extra, true) {
        Next::Start {
            extra,
            streak,
            delay,
        } => Some(Restart {
            extra: if afresh { Vec::new() } else { extra },
            streak,
            delay,
        }),
        Next::Stop => None,
    }
}

fn log_restart(id: &str, restart: &Restart) {
    let delay_ms = restart.delay.as_millis();
    if restart.streak < LOOPING_STREAK {
        tracing::info!(session = %id, delay_ms, "starting the agent again");
    } else {
        log_looping(id, restart.streak, delay_ms);
    }
}

fn log_looping(id: &str, streak: u32, delay_ms: u128) {
    tracing::warn!(session = %id, streak, delay_ms, "the agent keeps exiting at once; starting it again");
}

/// Whether the agent ended for good, and the relaunch request that still counts.
fn taken(
    sup: &Supervise,
    facts: &ExitFacts,
    ended_to_relaunch: bool,
) -> (bool, Option<RelaunchRequest>) {
    // a change that waits for rest never brings back an agent someone else ended
    // a tab restarts after its `/exit`, but that session still ended for good
    let stopped = matches!(after_agent_exit(facts), AfterExit::Stop)
        || (sup.fresh && ended_for_good(&sup.meta, &sup.ws));
    let request = take_relaunch_request(&sup.meta, &sup.ws, now_ms())
        .filter(|found| !found.when_idle || ended_to_relaunch || !stopped);

    (stopped, request)
}

async fn supervise(handle: SessionHandle, mut body: SpawnBody, mut sup: Supervise, born: u64) {
    let id = body.id.clone();
    let mut streak = 0_u32;
    let mut started = Instant::now();
    let mut relaunched = false;

    loop {
        let Ok(session) = handle.host.get(&id) else {
            break;
        };
        let child = session.pid().unwrap_or(0);
        record_launcher(&sup, &id, child);
        let ended_to_relaunch = wait_for_exit(&session, &sup).await;
        clear_launcher(&sup.meta, &sup.ws, child);
        // a park is no exit: nothing of it is handled
        if handle.parks() != born {
            return;
        }
        if kept_down(&sup.meta, &sup.ws) {
            break;
        }

        let facts = ExitFacts {
            elapsed: started.elapsed(),
            streak,
            // a tab's `/exit` ends one session, not the tab
            ended_for_good: handle.asked_to_stop(&id)
                || (!sup.fresh && ended_for_good(&sup.meta, &sup.ws)),
            signal: session.exit().and_then(|err| err.signal),
        };
        let (stopped, request) = taken(&sup, &facts, ended_to_relaunch);
        let exited = Exited {
            facts,
            stopped,
            relaunched,
        };
        let next = next_restart(&handle, &mut body, &mut sup, request.as_ref(), &exited).await;
        let Some(restart) = next else {
            break;
        };
        relaunched = request.is_some();
        // only a relaunch request restarts an agent asked to stop, and it lifts the stop; one sent since the exit holds
        if relaunched {
            handle.forget_stop(&id);
        }
        log_restart(&id, &restart);

        if let Some(found) = &request {
            apply_request(&handle, &mut body, &mut sup, found).await;
        } else {
            // each new session takes the launch settings as they are now
            refresh(&handle, &mut body, &mut sup).await;
        }

        let Some(again) = respawn(&handle, &body, &sup, born, restart).await else {
            return finish(&handle, &id, born);
        };
        streak = again.streak;
        started = again.started;
    }
    finish(&handle, &id, born);
}

/// A park since `born` has forgotten the session, and what has its id now is a newer supervisor's.
fn finish(handle: &SessionHandle, id: &str, born: u64) {
    if handle.parks() == born {
        handle.forget(id);
    }
}

fn error(status: u16, message: &str) -> Reply {
    Reply::json(status, &json!({ "error": message }))
}

fn pty_error(err: &error::Failure) -> Reply {
    error(status_of(err), &err.to_string())
}

fn json_body<Item: serde::de::DeserializeOwned>(bytes: &[u8]) -> Result<Item, Reply> {
    serde_json::from_slice(bytes).map_err(|err| error(400, &format!("bad body: {err}")))
}

/// Stop the agent session of `ws` for a person. One that does not run is already stopped.
#[must_use]
pub fn agent_stopper(core: Arc<crate::handler::Core>) -> crate::action_run::AgentStopper {
    Arc::new(move |ws| {
        // a person's stop ends whichever drives the workspace; actions run on a blocking thread
        if let Some(host) = core.chat()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.block_on(host.chat.stop(ws));
        }
        let handle = core.sessions().ok_or("the server hosts no sessions")?;
        let call = Call::Signal(ob_pty::agent_id(ws));
        let reply = answer(handle, &call, br#"{"signal":"term"}"#);

        match reply.status {
            // 409 is a child that has exited, and the stop is already marked
            200 | 404 | 409 => Ok(()),
            status => Err(format!("the agent did not stop ({status}): {}", reply.body)),
        }
    })
}

/// Answer every call but `attach`, which streams.
#[must_use]
pub fn answer(handle: &SessionHandle, call: &Call, bytes: &[u8]) -> Reply {
    match call {
        Call::Spawn => spawn(handle, bytes),
        Call::List => Reply::json(
            200,
            &json!({ "sessions": handle.host.list().iter().map(|text| json!({
                "id": text.id,
                "pid": text.pid,
                "running": text.exit.is_none(),
                "supervised": handle.supervised.lock().is_ok_and(|item| item.contains(&text.id)),
                "exit": text.exit.as_ref().map(exit_json),
            })).collect::<Vec<_>>() }),
        ),
        Call::Attach(_) => error(400, "attach streams"),
        Call::Input(id) => with_session(handle, id, |text| text.write(bytes)),
        Call::Resize(id) => match json_body::<ResizeBody>(bytes) {
            Ok(right) => with_session(handle, id, |text| {
                text.resize(ob_pty::Size {
                    rows: right.rows,
                    cols: right.cols,
                })
            }),
            Err(reply) => reply,
        },
        Call::Signal(id) => match json_body::<SignalBody>(bytes) {
            Ok(right) => with_session(handle, id, |text| {
                // marked first: the supervisor may see the exit before this returns
                handle.ask_to_stop(id);
                text.signal(match right.signal {
                    SignalName::Term => Signal::Term,
                    SignalName::Kill => Signal::Kill,
                })
            }),
            Err(reply) => reply,
        },
        Call::ReapWorkspace(ws) => {
            let ended: Vec<String> = handle.supervised.lock().map_or_default(|text| {
                text.iter()
                    .filter(|id| ob_pty::host::belongs_to(id, ws))
                    .cloned()
                    .collect()
            });
            for id in &ended {
                handle.ask_to_stop(id);
            }
            if let Ok(mut text) = handle.supervised.lock() {
                // a supervisor waiting to start the agent again must not bring it back
                text.retain(|id| !ob_pty::host::belongs_to(id, ws));
            }

            let (dropped, kept) = handle.host.reap_workspace(ws);

            Reply::json(200, &json!({ "reaped": dropped, "kept": kept }))
        }
        Call::Reap(id) => match handle.host.reap(id) {
            Ok(()) => Reply::json(200, &json!({ "ok": true })),
            Err(err) => pty_error(&err),
        },
    }
}

fn with_session(
    handle: &SessionHandle,
    id: &str,
    file: impl FnOnce(&Session) -> Result<(), error::Failure>,
) -> Reply {
    match handle.host.get(id).and_then(|text| file(&text)) {
        Ok(()) => Reply::json(200, &json!({ "ok": true })),
        Err(err) => pty_error(&err),
    }
}

fn spawn(handle: &SessionHandle, bytes: &[u8]) -> Reply {
    match json_body(bytes) {
        Ok(body) => start(handle, &body),
        Err(reply) => reply,
    }
}

fn start(handle: &SessionHandle, body: &SpawnBody) -> Reply {
    if !crate::session_route::valid_id(&body.id) {
        return error(400, "bad session id");
    }
    let spec = body.spec();
    let session = match handle.host.spawn(&body.id, &spec, body.size()) {
        Ok(text) => text,
        Err(err) => {
            // a pane claims an agent still shutting down: it must come back for that pane
            if matches!(err, error::Failure::Exists(_)) {
                handle.forget_stop(&body.id);
            }
            return pty_error(&err);
        }
    };
    if let Some(sup) = body.supervise.clone() {
        record_mods(&sup);
        // a new start already reads the settings a waiting change stored
        if ob_pty::supervise::waits_for_rest(&sup.meta, &sup.ws) {
            drop(std::fs::remove_file(
                ob_pty::supervise::relaunch_request_path(&sup.meta, &sup.ws),
            ));
        }
        if let Some(dir) = &handle.holders {
            // a failed write is logged, and the agent runs without it
            let _recorded = crate::holder_run::write_body(dir, body);
        }
        handle.supervising(&body.id, &sup);
        tokio::spawn(supervise(handle.clone(), body.clone(), sup, handle.parks()));
    }

    Reply::json(200, &json!({ "id": body.id, "pid": session.pid() }))
}

/// The attach stream of `id`: the replay, then live output, then the exit frame. The session does not care if the client leaves.
///
/// # Errors
///
/// Returns `Err` with the reply to send when `id` is not a session or the pump thread cannot be started.
pub fn attach(handle: &SessionHandle, id: &str) -> Result<AttachStream, Reply> {
    let session = handle.host.get(id).map_err(|err| pty_error(&err))?;
    let attached = session.attach();
    let (tx, rx) = mpsc::channel::<Bytes>(BACKLOG);
    if !attached.replay.is_empty() {
        drop(tx.try_send(frame(TAG_OUTPUT, &attached.replay)));
    }
    // the pump hands over on a std channel; one blocking thread moves it to the async body and ends when either side goes
    std::thread::Builder::new()
        .name("obd-attach".into())
        .spawn(move || {
            while let Ok(event) = attached.events.recv() {
                let (bytes, last) = match event {
                    Event::Output(right) => (frame(TAG_OUTPUT, &right), false),
                    Event::Exit(info) => (exit_frame(&info), true),
                };
                if tx.blocking_send(bytes).is_err() || last {
                    break;
                }
            }
        })
        .map_err(|err| error(500, &err.to_string()))?;

    Ok(AttachStream { rx })
}

fn exit_frame(info: &ExitInfo) -> Bytes {
    frame(TAG_EXIT, exit_json(info).to_string().as_bytes())
}

/// The body of an attach response.
#[derive(Debug)]
pub struct AttachStream {
    rx: mpsc::Receiver<Bytes>,
}

impl Body for AttachStream {
    type Data = Bytes;
    type Error = std::convert::Infallible;

    fn poll_frame(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Result<Frame<Bytes>, Self::Error>>> {
        self.rx
            .poll_recv(cx)
            .map(|item| item.map(|right| Ok(Frame::data(right))))
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    fn facts(elapsed_s: u64, streak: u32, ended: bool, signal: Option<&str>) -> ExitFacts {
        ExitFacts {
            elapsed: Duration::from_secs(elapsed_s),
            streak,
            ended_for_good: ended,
            signal: signal.map(str::to_owned),
        }
    }

    fn start(extra: &[&str], streak: u32, delay_s: u64) -> Next {
        Next::Start {
            extra: extra.iter().map(|text| (*text).to_owned()).collect(),
            streak,
            delay: Duration::from_secs(delay_s),
        }
    }

    #[rstest]
    #[case::long_run_resumes(facts(60, 0, false, None), start(&["--continue"], 0, 0))]
    #[case::first_quick_exit_resumes(facts(1, 0, false, None), start(&["--continue"], 1, 0))]
    #[case::second_quick_exit_starts_fresh(facts(1, 1, false, None), start(&[], 2, 0))]
    #[case::third_quick_exit_backs_off(facts(1, 2, false, None), start(&[], 3, 1))]
    #[case::user_ended_it(facts(60, 0, true, None), Next::Stop)]
    #[case::terminated(facts(60, 0, false, Some("SIGTERM")), Next::Stop)]
    #[case::killed(facts(60, 0, false, Some("SIGKILL")), Next::Stop)]
    #[case::crashed_restarts(facts(60, 0, false, Some("SIGSEGV")), start(&["--continue"], 0, 0))]
    fn the_exit_policy_decides_the_next_step(#[case] file: ExitFacts, #[case] want: Next) {
        assert_eq!(next_step(None, &file, &[], true), want);
    }

    #[test]
    fn a_relaunch_request_beats_the_policy_and_resets_the_streak() {
        let reply = RelaunchRequest {
            session: SessionMode::Continue,
            prompt: "go".into(),
            requested_at_ms: 0,
            when_idle: false,
        };

        assert_eq!(
            next_step(Some(&reply), &facts(1, 2, true, Some("SIGTERM")), &[], true),
            start(&["--continue", "--", "go"], 0, 0)
        );
    }

    #[test]
    fn a_resume_with_no_conversation_drops_the_flag() {
        let first = vec!["--model".to_owned(), "x".to_owned()];

        assert_eq!(
            next_step(None, &facts(60, 0, false, None), &first, false),
            start(&["--model", "x"], 0, 0)
        );
    }

    #[test]
    fn only_a_prompt_input_exit_ends_a_session_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("agent").join("w.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let check = |text: &str| {
            std::fs::write(&file, text).unwrap();
            ended_for_good(dir.path(), "w")
        };

        assert!(check(r#"{"state":"end","reason":"prompt_input_exit"}"#));
        assert!(!check(r#"{"state":"end","reason":"clear"}"#));
        assert!(!check(
            r#"{"state":"working","reason":"prompt_input_exit"}"#
        ));
        assert!(!ended_for_good(dir.path(), "other"));
    }

    fn spawn_body(id: &str, script: &str, cwd: &Path, supervise: Option<&Path>) -> String {
        json!({
            "id": id,
            "cwd": cwd,
            "supervise": supervise.map(|meta| json!({
                "ws": id, "meta": meta, "head": ["sh", "-c", script, "sh"],
            })),
            "argv": ["sh", "-c", script],
        })
        .to_string()
    }

    fn tab_body(script: &str, cwd: &Path, meta: &Path) -> String {
        json!({
            "id": "w",
            "cwd": cwd,
            "supervise": {
                "ws": "@root", "meta": meta, "head": ["sh", "-c", script, "sh"], "fresh": true,
            },
            "argv": ["sh", "-c", script, "sh"],
        })
        .to_string()
    }

    #[tokio::test]
    async fn a_tab_starts_fresh_after_its_session_ends_until_it_is_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(
            meta.join("agent/@root.json"),
            r#"{"state":"end","reason":"prompt_input_exit"}"#,
        )
        .unwrap();
        let handle = SessionHandle::native();
        // the first session ends at once, the next one stays
        let script = format!(
            "echo \"run $@\" >> {0}; if [ $(wc -l < {0}) -gt 1 ]; then exec sleep 30; fi",
            out.display()
        );
        let body = tab_body(&script, dir.path(), &meta);

        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 2).await;
        stop_and_wait(&handle).await;

        assert_eq!(std::fs::read_to_string(&out).unwrap(), "run \nrun \n");
    }

    #[tokio::test]
    async fn a_relaunch_that_exits_at_once_puts_the_orchestrators_setting_back() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        let model = |id: &str| ob_ws::launch_of(BTreeMap::new(), vec!["--model".into(), id.into()]);
        ob_launch::change_orchestrator(&meta, |held| Some(held.replaced_by(Some(model("haiku")))))
            .unwrap();
        let handle = SessionHandle::native();
        // the first start waits, the restart it is asked for exits at once, the one after the undo exits too
        let script = format!(
            "echo \"$@\" >> {0}; if [ $# -eq 0 ]; then exec sleep 30; fi",
            out.display()
        );
        let body = tab_body(&script, dir.path(), &meta);
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 1).await;

        ob_pty::supervise::write_relaunch_request(
            &meta,
            "@root",
            &RelaunchRequest {
                session: SessionMode::Continue,
                prompt: String::new(),
                requested_at_ms: now_ms(),
                when_idle: true,
            },
        )
        .unwrap();
        wait_for_lines(&out, 4).await;
        stop_and_wait(&handle).await;

        assert_eq!(
            std::fs::read_to_string(&out).unwrap(),
            "\n--continue\n--continue\n\n"
        );
        let held = ob_launch::chosen_orchestrator(&meta);
        assert_eq!((held.launch, held.error.as_deref()), (None, Some(UNDONE)));
    }

    #[tokio::test]
    async fn a_launch_that_cannot_be_built_puts_the_orchestrators_setting_back() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        let launch = ob_ws::launch_of(BTreeMap::new(), vec!["--model".into(), "haiku".into()]);
        ob_launch::change_orchestrator(&meta, |held| Some(held.replaced_by(Some(launch)))).unwrap();
        let handle = SessionHandle::native()
            .with_rebuild(Arc::new(|_, _| Err(ob_launch::Failure::say("no config"))));
        let script = format!(
            "echo run >> {0}; if [ $# -eq 0 ]; then exec sleep 30; fi",
            out.display()
        );
        let body = tab_body(&script, dir.path(), &meta);
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 1).await;

        ob_pty::supervise::write_relaunch_request(
            &meta,
            "@root",
            &RelaunchRequest {
                session: SessionMode::Continue,
                prompt: String::new(),
                requested_at_ms: now_ms(),
                when_idle: true,
            },
        )
        .unwrap();
        wait_for_lines(&out, 3).await;
        stop_and_wait(&handle).await;

        let held = ob_launch::chosen_orchestrator(&meta);
        assert_eq!((held.launch, held.error.as_deref()), (None, Some(UNBUILT)));
    }

    #[test]
    fn a_tabs_exit_leaves_a_waiting_change_for_no_one() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(
            meta.join("agent/@root.json"),
            r#"{"state":"end","reason":"prompt_input_exit"}"#,
        )
        .unwrap();
        let body: SpawnBody = serde_json::from_str(&tab_body("true", dir.path(), &meta)).unwrap();
        ob_pty::supervise::write_relaunch_request(
            &meta,
            "@root",
            &RelaunchRequest {
                session: SessionMode::Continue,
                prompt: String::new(),
                requested_at_ms: now_ms(),
                when_idle: true,
            },
        )
        .unwrap();

        let (stopped, request) = taken(&body.supervise.unwrap(), &facts(1, 0, false, None), false);

        assert_eq!((stopped, request.is_none()), (true, true));
    }

    #[rstest::rstest]
    #[case::orchestrator("@root", true, false, "run \nrun new\n")]
    #[case::workspace("w1", false, false, "run \nrun new --continue\n")]
    #[case::check_wake("w1", false, true, "run \nrun wake --continue\n")]
    #[tokio::test]
    async fn a_restarted_session_takes_the_current_launch(
        #[case] ws: &str,
        #[case] fresh: bool,
        #[case] check_wake: bool,
        #[case] runs: &str,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(&meta).unwrap();
        let script = format!(
            "echo \"run $@\" >> {0}; if [ $# -gt 0 ]; then exec sleep 30; fi",
            out.display()
        );
        let head = ["sh", "-c", &script, "sh"].map(str::to_owned);
        let handle = SessionHandle::native().with_rebuild(Arc::new(move |_ws: &str, role| {
            let named = match role {
                LaunchRole::CheckWake => "wake",
                LaunchRole::Implementer => "new",
            };
            Ok(Supervised {
                head: head.iter().cloned().chain([named.to_owned()]).collect(),
                tail: Vec::new(),
                env: BTreeMap::new(),
            })
        }));
        let body = json!({
            "id": "w",
            "cwd": dir.path(),
            "supervise": {
                "ws": ws, "meta": meta, "head": ["sh", "-c", &script, "sh"], "fresh": fresh,
                "checkWake": check_wake,
            },
            "argv": ["sh", "-c", &script, "sh"],
        })
        .to_string();

        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 2).await;
        stop_and_wait(&handle).await;

        assert_eq!(std::fs::read_to_string(&out).unwrap(), runs);
    }

    #[tokio::test]
    async fn ending_an_agent_leaves_neither_it_nor_its_supervisor() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        let handle = SessionHandle::native();
        let body = tab_body("exec sleep 30", dir.path(), &meta);
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);

        let ended = handle.end_agent("w", Duration::from_secs(20)).await;

        assert_eq!(
            (ended, handle.running("w"), handle.watched("w")),
            (true, false, false)
        );
    }

    #[tokio::test]
    async fn a_parked_agent_comes_back_on_its_conversation() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let mut handle = SessionHandle::native();
        handle.holders = Some(crate::holder_run::holders_dir(&meta));
        let script = format!("echo \"$@\" >> {}; cat", out.display());
        let body = spawn_body("w", &script, dir.path(), Some(&meta));
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 1).await;

        drop(handle.park_all().await);
        let parked = (handle.running("w"), handle.busy());
        handle.reopen();
        for id in handle.parked() {
            handle.resume(&id).await.unwrap();
        }
        wait_for_lines(&out, 2).await;
        handle.stop_all();

        assert_eq!(parked, (false, false));
        let runs = std::fs::read_to_string(&out).unwrap();
        assert_eq!(runs.lines().collect::<Vec<_>>(), ["", "--continue"]);
    }

    #[tokio::test]
    async fn a_server_that_is_closing_brings_no_parked_agent_back() {
        let dir = tempfile::tempdir().unwrap();
        let mut handle = SessionHandle::native();
        handle.holders = Some(crate::holder_run::holders_dir(dir.path()));

        let before = handle.resume("w").await;
        handle.leave_parked();

        assert_eq!(
            (before, handle.resume("w").await),
            (Ok(()), Err("the server is closing"))
        );
    }

    #[rstest]
    #[case::older(Some(r#"{"version":"1.0.0","buildTime":1.0}"#), true)]
    #[case::same(Some(r#"{"version":"1.0.0","buildTime":2.0}"#), false)]
    #[case::unrecorded(None, true)]
    fn only_a_holder_of_an_older_build_is_stale(#[case] record: Option<&str>, #[case] want: bool) {
        let meta = tempfile::tempdir().unwrap();
        let dir = crate::holder_run::holders_dir(meta.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agent-w.id"), "agent-w").unwrap();
        if let Some(record) = record {
            std::fs::write(ob_pty::holder::version_path(&dir, "agent-w"), record).unwrap();
        }
        let handle = SessionHandle::native().with_build(BuildId {
            version: "1.0.0".into(),
            build_time: Some(2.0),
        });

        let held = ob_pty::holder::listed(&dir);

        assert_eq!(handle.stale(&dir, &held[0]), want);
    }

    #[rstest]
    #[case::prompt("/usr/bin/zsh -i", false, true)]
    #[case::login("-bash", false, true)]
    #[case::running_something("/bin/bash", true, false)]
    #[case::script("bash build.sh", false, false)]
    #[case::editor("/usr/bin/vim notes.md", false, false)]
    fn only_a_shell_at_its_prompt_is_idle(
        #[case] command: &str,
        #[case] child: bool,
        #[case] want: bool,
    ) {
        let info = |pid, ppid, command: &str| ProcInfo {
            pid,
            ppid,
            comm: String::new(),
            command: command.to_owned(),
            cpu_percent: 0.0,
            cpu_seconds: 0.0,
            rss_kb: 0,
            elapsed_seconds: 0.0,
            env: BTreeMap::new().into_iter().collect(),
            cwd: None,
            proc_state: None,
        };
        let mut procs = vec![info(7, 1, command)];
        procs.extend(child.then(|| info(8, 7, "make build")));

        assert_eq!(idle_shell(&procs, 7), want);
    }

    async fn stop_and_wait(handle: &SessionHandle) {
        let stop = answer(handle, &Call::Signal("w".into()), br#"{"signal":"term"}"#);
        assert_eq!(stop.status, 200);
        tokio::time::timeout(Duration::from_secs(30), wait_idle(handle))
            .await
            .unwrap();
    }

    async fn wait_idle(handle: &SessionHandle) {
        while handle.busy() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn wait_gone(file: &Path) {
        while file.exists() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn wait_launcher(meta: &Path) -> Launcher {
        loop {
            if let Some(line) = ob_pty::supervise::read_launcher(meta, "w") {
                return line;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn wait_for_lines(file: &Path, num: usize) {
        tokio::time::timeout(Duration::from_secs(30), async {
            while std::fs::read_to_string(file)
                .unwrap_or_default()
                .lines()
                .count()
                < num
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn first_output(stream: &mut AttachStream, want: &str) -> String {
        let mut text = String::new();
        while !text.contains(want) {
            let right = tokio::time::timeout(Duration::from_secs(20), stream.rx.recv())
                .await
                .unwrap()
                .unwrap();
            text.push_str(&String::from_utf8_lossy(&right[5..]));
        }
        text
    }

    fn output_text(frames: &[ob_pty::frame::Frame]) -> String {
        frames
            .iter()
            .filter_map(|frame| match frame {
                ob_pty::frame::Frame::Output(bytes) => {
                    Some(String::from_utf8_lossy(bytes).into_owned())
                }
                ob_pty::frame::Frame::Exit(_) => None,
            })
            .collect()
    }

    /// What a GUI terminal reads from the socket wire of session `id` until "hello" shows.
    fn socket_output(sock: &Path, id: &str) -> String {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let mut stream = std::os::unix::net::UnixStream::connect(sock).unwrap();
        stream
            .write_all(format!("{{\"op\":\"attach\",\"id\":\"{id}\"}}\n").as_bytes())
            .unwrap();
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let mut decoder = ob_pty::frame::FrameDecoder::default();
        let mut seen = String::new();
        let mut chunk = [0_u8; 4096];
        while !seen.contains("hello") {
            let count = reader.read(&mut chunk).unwrap();
            seen.push_str(&output_text(&decoder.push(&chunk[..count]).unwrap()));
        }

        seen
    }

    fn listed(handle: &SessionHandle) -> Vec<String> {
        let reply = answer(handle, &Call::List, b"");
        let body: Value = serde_json::from_str(&reply.body).unwrap();

        body["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    }

    #[tokio::test]
    async fn a_take_over_counts_the_agents_and_holds_requests_until_it_ends() {
        let meta = tempfile::tempdir().unwrap();
        let held_dir = crate::holder_run::holders_dir(meta.path());
        std::fs::create_dir_all(&held_dir).unwrap();
        for id in ["gui-a-shell", "agent-b", "agent-a"] {
            std::fs::write(held_dir.join(format!("{id}.id")), id).unwrap();
        }
        let handle = SessionHandle::holding(meta.path(), 100, "unused".into());
        let at = |done, current: &str, pending: &[&str]| {
            Some(Restore {
                done,
                total: 2,
                current: Some(current.to_owned()),
                pending: pending.iter().map(|ws| (*ws).to_owned()).collect(),
            })
        };

        let held = handle.begin_restore();
        assert_eq!(handle.restoring(), at(0, "a", &["a", "b"]));
        assert!(handle.busy());
        let waited = tokio::time::timeout(Duration::ZERO, handle.restored()).await;
        assert!(waited.is_err(), "a request waits for the take-over");

        let seen = Mutex::new(Vec::new());
        handle.restore_held(&held, || seen.lock().unwrap().push(handle.restoring()));

        let done = Some(Restore {
            done: 2,
            total: 2,
            current: None,
            pending: Vec::new(),
        });
        assert_eq!(seen.into_inner().unwrap(), [at(1, "b", &["b"]), done, None]);
        handle.restored().await;
    }

    #[tokio::test]
    async fn the_route_and_the_socket_attach_to_one_agent_session() {
        let dir = tempfile::tempdir().unwrap();
        let handle = SessionHandle::native();
        let sock = dir.path().join(ob_pty::SOCKET_NAME);
        handle.serve_wire(&sock).unwrap();
        let id = ob_pty::agent_id("w1");
        let spawned = answer(
            &handle,
            &Call::Spawn,
            spawn_body(&id, "echo hello; cat", dir.path(), None).as_bytes(),
        );
        assert_eq!(spawned.status, 200);

        let mut tmux = attach(&handle, &id).unwrap();
        first_output(&mut tmux, "hello").await;
        let gui = tokio::task::spawn_blocking(move || socket_output(&sock, &id));

        assert!(
            gui.await.unwrap().contains("hello"),
            "the socket client sees what the route client saw"
        );
        assert_eq!(listed(&handle), [ob_pty::agent_id("w1")]);
        let killed = answer(
            &handle,
            &Call::Signal(ob_pty::agent_id("w1")),
            br#"{"signal":"kill"}"#,
        );
        assert_eq!(killed.status, 200);
        wait_idle(&handle).await;
    }

    #[tokio::test]
    async fn ending_a_workspace_leaves_no_session_of_it_and_keeps_the_others() {
        let dir = tempfile::tempdir().unwrap();
        let handle = SessionHandle::native();
        for id in [
            "agent-w1",
            "gui-w1-claude",
            "gui-w1-shell",
            "gui-w10-claude",
            "gui-w2-shell",
        ] {
            let spawned = answer(
                &handle,
                &Call::Spawn,
                spawn_body(id, "cat", dir.path(), None).as_bytes(),
            );
            assert_eq!(spawned.status, 200, "{id}");
        }

        let reply = answer(&handle, &Call::ReapWorkspace("w1".into()), b"");

        assert_eq!(reply.status, 200);
        assert_eq!(listed(&handle), ["gui-w10-claude", "gui-w2-shell"]);
        for id in ["gui-w10-claude", "gui-w2-shell"] {
            let killed = answer(&handle, &Call::Signal(id.into()), br#"{"signal":"kill"}"#);
            assert_eq!(killed.status, 200);
        }
        wait_idle(&handle).await;
    }

    #[rstest::rstest]
    #[case::signal(Call::Signal(ob_pty::agent_id("w")), br#"{"signal":"kill"}"#.as_slice())]
    #[case::reap(Call::ReapWorkspace("w".into()), b"".as_slice())]
    #[tokio::test]
    async fn a_requested_stop_settles_the_turn_before_it_returns(
        #[case] call: Call,
        #[case] body: &[u8],
    ) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let handle = SessionHandle::native();
        let spawn = spawn_body(&ob_pty::agent_id("w"), "cat", dir.path(), Some(&meta));
        assert_eq!(answer(&handle, &Call::Spawn, spawn.as_bytes()).status, 200);

        assert_eq!(answer(&handle, &call, body).status, 200);

        // the helper records the session id as its workspace
        assert!(meta.join("agent/agent-w.settled").exists());
        wait_idle(&handle).await;
    }

    #[tokio::test]
    async fn ending_a_workspace_stops_its_supervisor_from_starting_the_agent_again() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let handle = SessionHandle::native();
        let spawned = answer(
            &handle,
            &Call::Spawn,
            spawn_body(&ob_pty::agent_id("w"), "cat", dir.path(), Some(&meta)).as_bytes(),
        );
        assert_eq!(spawned.status, 200);
        assert!(handle.busy());

        let reply = answer(&handle, &Call::ReapWorkspace("w".into()), b"");

        assert_eq!(reply.status, 200);
        assert!(
            !handle.busy(),
            "nothing runs and nothing is supervised any more"
        );
    }

    #[tokio::test]
    async fn a_session_outlives_its_client_and_a_new_one_replays_the_screen() {
        let dir = tempfile::tempdir().unwrap();
        let handle = SessionHandle::native();
        let spawned = answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", "echo hello; cat", dir.path(), None).as_bytes(),
        );
        assert_eq!(spawned.status, 200);

        let mut first = attach(&handle, "w").unwrap();
        first_output(&mut first, "hello").await;
        drop(first);

        assert!(handle.busy(), "detaching does not end the session");
        let mut again = attach(&handle, "w").unwrap();
        let replay = first_output(&mut again, "hello").await;
        assert!(replay.contains("hello"));
        assert_eq!(
            answer(&handle, &Call::Input("w".into()), b"typed\n").status,
            200
        );
        first_output(&mut again, "typed").await;

        let signal = answer(&handle, &Call::Signal("w".into()), br#"{"signal":"kill"}"#);
        assert_eq!(signal.status, 200);
        while handle.busy() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(answer(&handle, &Call::Reap("w".into()), b"").status, 200);
    }

    #[tokio::test]
    async fn a_second_spawn_of_a_running_name_is_a_409_and_an_unknown_name_a_404() {
        let dir = tempfile::tempdir().unwrap();
        let handle = SessionHandle::native();
        let body = spawn_body("w", "cat", dir.path(), None);

        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 409);
        assert_eq!(
            answer(&handle, &Call::Input("nope".into()), b"x").status,
            404
        );
        assert_eq!(answer(&handle, &Call::Spawn, b"{").status, 400);
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_supervised_agent_relaunches_on_a_request_then_stays_down_once_ended_for_good() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(
            meta.join("agent/w.json"),
            r#"{"state":"end","reason":"prompt_input_exit"}"#,
        )
        .unwrap();
        ob_pty::supervise::write_relaunch_request(
            &meta,
            "w",
            &RelaunchRequest {
                session: SessionMode::Continue,
                prompt: "hi".into(),
                requested_at_ms: now_ms(),
                when_idle: false,
            },
        )
        .unwrap();
        let handle = SessionHandle::native();
        let script = format!("echo \"$@\" >> {}", out.display());

        let spawned = answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", &script, dir.path(), Some(&meta)).as_bytes(),
        );
        assert_eq!(spawned.status, 200);
        tokio::time::timeout(Duration::from_secs(30), wait_idle(&handle))
            .await
            .unwrap();

        let runs = std::fs::read_to_string(&out).unwrap();
        assert_eq!(runs.lines().collect::<Vec<_>>(), ["", "--continue -- hi"]);
        assert!(!ob_pty::supervise::launcher_path(&meta, "w").exists());
        assert!(!ob_pty::supervise::relaunch_request_path(&meta, "w").exists());
        assert!(
            !meta.join("agent").join("w.launcher.json").exists(),
            "the launcher file is withdrawn"
        );
    }

    /// An agent that handles SIGTERM exits with a code, not by the signal.
    #[tokio::test]
    async fn an_agent_a_client_asked_to_stop_stays_down_though_it_exits_with_a_code() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let handle = SessionHandle::native();
        let script = format!(
            "trap 'exit 143' TERM; echo run >> {}; while :; do sleep 0.05; done",
            out.display()
        );
        let body = spawn_body("w", &script, dir.path(), Some(&meta));
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 1).await;

        let signal = answer(&handle, &Call::Signal("w".into()), br#"{"signal":"term"}"#);
        assert_eq!(signal.status, 200);
        let stayed_down = tokio::time::timeout(Duration::from_secs(10), wait_idle(&handle)).await;
        handle.stop_all();

        assert!(stayed_down.is_ok(), "the agent was started again");
        assert_eq!(std::fs::read_to_string(&out).unwrap(), "run\n");
    }

    #[tokio::test]
    async fn a_pane_that_claims_an_agent_still_shutting_down_gets_it_started_again() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let release = dir.path().join("release");
        let handle = SessionHandle::native();
        let script = format!(
            "trap 'while [ ! -e {1} ]; do sleep 0.05; done; exit 143' TERM; echo run >> {0}; while :; do sleep 0.05; done",
            out.display(),
            release.display()
        );
        let body = spawn_body("w", &script, dir.path(), Some(&meta));
        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 200);
        wait_for_lines(&out, 1).await;
        let signal = answer(&handle, &Call::Signal("w".into()), br#"{"signal":"term"}"#);
        assert_eq!(signal.status, 200);

        assert_eq!(answer(&handle, &Call::Spawn, body.as_bytes()).status, 409);
        std::fs::write(&release, "").unwrap();

        wait_for_lines(&out, 2).await;
        handle.stop_all();
    }

    #[tokio::test]
    async fn an_agent_that_exits_while_its_workspace_is_removed_stays_down() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(&meta).unwrap();
        let removing = json!({ "since": "2026-12-01T00:00:00Z", "pid": std::process::id() });
        let state = json!({ "version": 1, "workspaces": {
            "w": { "created": "now", "repos": {}, "removing": removing }
        } });
        std::fs::write(meta.join("state.json"), state.to_string()).unwrap();
        let handle = SessionHandle::native();
        let script = format!("echo run >> {}", out.display());
        let body = spawn_body("w", &script, dir.path(), Some(&meta));

        drop(answer(&handle, &Call::Spawn, body.as_bytes()));
        tokio::time::timeout(Duration::from_secs(30), wait_idle(&handle))
            .await
            .unwrap();

        assert_eq!(std::fs::read_to_string(&out).unwrap(), "run\n");
    }

    #[rstest]
    #[case::paused(
        r#"{"version":1,"workspaces":{"w1":{"repos":{},"iceboxed":{"since":"x","reason":"frozen"}}}}"#,
        true
    )]
    #[case::open(r#"{"version":1,"workspaces":{"w1":{"repos":{}}}}"#, false)]
    fn only_a_paused_workspace_is_iceboxed(#[case] state: &str, #[case] want: bool) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), state).unwrap();

        assert_eq!(iceboxed(dir.path(), "w1"), want);
    }

    #[rstest]
    #[case::removal("removing", json!({ "since": "2026-12-01T00:00:00Z", "pid": std::process::id() }))]
    #[case::icebox("iceboxed", json!({ "since": "2026-12-01T00:00:00Z" }))]
    #[tokio::test]
    async fn a_workspace_put_away_during_the_restart_delay_keeps_the_agent_down(
        #[case] mark: &str,
        #[case] value: Value,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        std::fs::create_dir_all(&meta).unwrap();
        let handle = SessionHandle::native();
        let text = spawn_body("w", "true", dir.path(), None);
        drop(answer(&handle, &Call::Spawn, text.as_bytes()));
        while handle.host.get("w").is_ok_and(|session| session.running()) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        handle.supervised.lock().unwrap().insert("w".to_owned());
        let mut state = json!({ "version": 1, "workspaces": {
            "w": { "created": "now", "repos": {} }
        } });
        state["workspaces"]["w"][mark] = value;
        std::fs::write(meta.join("state.json"), state.to_string()).unwrap();
        let body: SpawnBody =
            serde_json::from_str(&spawn_body("w", "true", dir.path(), Some(&meta))).unwrap();
        let sup = body.supervise.clone().unwrap();
        let restart = Restart {
            extra: Vec::new(),
            streak: 0,
            delay: Duration::ZERO,
        };

        assert!(respawn(&handle, &body, &sup, 0, restart).await.is_none());
    }

    #[tokio::test]
    async fn a_request_file_made_while_the_agent_runs_ends_it_and_starts_it_with_the_prompt() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let handle = SessionHandle::native();
        let script = format!("echo \"$@\" >> {}; cat", out.display());
        let body = spawn_body("w", &script, dir.path(), Some(&meta));

        drop(answer(&handle, &Call::Spawn, body.as_bytes()));
        wait_for_lines(&out, 1).await;
        let request = RelaunchRequest {
            session: SessionMode::Fresh,
            prompt: "again".into(),
            requested_at_ms: now_ms(),
            when_idle: false,
        };
        ob_pty::supervise::write_relaunch_request(&meta, "w", &request).unwrap();
        wait_for_lines(&out, 2).await;

        let runs = std::fs::read_to_string(&out).unwrap();
        assert_eq!(runs.lines().collect::<Vec<_>>(), ["", "-- again"]);
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_relaunch_starts_the_agent_on_the_rebuilt_argv_and_env() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let script = format!("echo \"$GONE$FLAVOUR $@\" >> {}; cat", out.display());
        let head = ["sh", "-c", &script, "sh", "--model", "new"].map(str::to_owned);
        let handle = SessionHandle::native().with_rebuild(Arc::new(move |_ws: &str, _| {
            Ok(Supervised {
                head: head.to_vec(),
                tail: Vec::new(),
                env: [("FLAVOUR".to_owned(), "fresh".to_owned())].into(),
            })
        }));
        let body = spawn_body("w", &script, dir.path(), Some(&meta));

        let mut body: Value = serde_json::from_str(&body).unwrap();
        body["env"] = json!({ "GONE": "old-" });
        body["supervise"]["launchEnv"] = json!(["GONE"]);
        let body = body.to_string();

        drop(answer(&handle, &Call::Spawn, body.as_bytes()));
        wait_for_lines(&out, 1).await;
        let request = RelaunchRequest {
            session: SessionMode::Fresh,
            prompt: "go".into(),
            requested_at_ms: now_ms(),
            when_idle: false,
        };
        ob_pty::supervise::write_relaunch_request(&meta, "w", &request).unwrap();
        wait_for_lines(&out, 2).await;

        let runs = std::fs::read_to_string(&out).unwrap();
        assert_eq!(
            runs.lines().collect::<Vec<_>>(),
            ["old- ", "fresh --model new -- go"]
        );
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_waiting_change_that_cannot_be_read_tells_the_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(meta.join("agent/w.json"), r#"{"state":"idle"}"#).unwrap();
        let handle = SessionHandle::native().with_rebuild(Arc::new(|_ws: &str, _| {
            Err(ob_launch::Failure::say("unreadable".to_owned()))
        }));
        let script = format!("echo \"$@\" >> {}; cat", out.display());
        drop(answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", &script, dir.path(), Some(&meta)).as_bytes(),
        ));
        wait_for_lines(&out, 1).await;
        let request = RelaunchRequest {
            session: SessionMode::Continue,
            prompt: String::new(),
            requested_at_ms: now_ms(),
            when_idle: true,
        };
        ob_pty::supervise::write_relaunch_request(&meta, "w", &request).unwrap();
        wait_for_lines(&out, 2).await;

        assert!(ob_fs::inbox::has_unread(&meta, "w"));
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_change_that_waits_for_rest_restarts_only_once_the_turn_is_over() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let out = dir.path().join("runs");
        let record = meta.join("agent/w.json");
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(&record, r#"{"state":"busy"}"#).unwrap();
        let handle = SessionHandle::native();
        let script = format!("echo \"$@\" >> {}; cat", out.display());
        drop(answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", &script, dir.path(), Some(&meta)).as_bytes(),
        ));
        wait_for_lines(&out, 1).await;
        let request = RelaunchRequest {
            session: SessionMode::Continue,
            prompt: String::new(),
            requested_at_ms: 1,
            when_idle: true,
        };
        ob_pty::supervise::write_relaunch_request(&meta, "w", &request).unwrap();

        tokio::time::sleep(POLL * 3).await;
        assert!(ob_pty::supervise::waits_for_rest(&meta, "w"));

        std::fs::write(&record, r#"{"state":"done"}"#).unwrap();
        wait_for_lines(&out, 2).await;

        let runs = std::fs::read_to_string(&out).unwrap();
        assert_eq!(runs.lines().collect::<Vec<_>>(), ["", "--continue"]);
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_stale_request_file_is_removed_and_the_running_agent_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let handle = SessionHandle::native();
        drop(answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", "cat", dir.path(), Some(&meta)).as_bytes(),
        ));
        let stale = RelaunchRequest {
            session: SessionMode::Fresh,
            prompt: "old".into(),
            requested_at_ms: 1,
            when_idle: false,
        };
        ob_pty::supervise::write_relaunch_request(&meta, "w", &stale).unwrap();
        let file = ob_pty::supervise::relaunch_request_path(&meta, "w");
        tokio::time::timeout(Duration::from_secs(30), wait_gone(&file))
            .await
            .unwrap();

        let listed = answer(&handle, &Call::List, b"");
        let rows = serde_json::from_str::<Value>(&listed.body).unwrap();
        assert_eq!(rows["sessions"][0]["running"], true);
        handle.stop_all();
    }

    #[tokio::test]
    async fn a_supervised_agent_records_itself_as_its_own_launcher() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path().join("meta");
        let handle = SessionHandle::native();

        let spawned = answer(
            &handle,
            &Call::Spawn,
            spawn_body("w", "cat", dir.path(), Some(&meta)).as_bytes(),
        );
        let pid = serde_json::from_str::<Value>(&spawned.body).unwrap()["pid"]
            .as_u64()
            .unwrap();
        let launcher = tokio::time::timeout(Duration::from_secs(20), wait_launcher(&meta))
            .await
            .unwrap();

        assert_eq!(
            (u64::from(launcher.pid), u64::from(launcher.child)),
            (pid, pid)
        );
        std::fs::write(
            meta.join("agent/w.json"),
            r#"{"state":"end","reason":"prompt_input_exit"}"#,
        )
        .unwrap();
        handle.stop_all();
    }
}
