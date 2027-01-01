//! Start, serve and exit: the pid-file lock, the bound socket and the loop between them.

use ob_refresh::worklist_board::Scope;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context as _;
use http_body_util::{BodyExt, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::UnixListener;
use tokio::task::JoinSet;

use crate::close_down::close_down;
use crate::daemon_beats::{
    Beat, Beats, PassState, delayed, owned_passes, stop_upstream, sweep_exit, upstream_status,
};
use crate::events::HEARTBEAT;
use crate::files::{
    self, Hold, HoldTracker, hold_of, inode_of, meta_dir, read_pid, socket_path, take_pid_file,
};
use crate::handler::{Core, IDLE_EXIT, Reply, Route, route};
use crate::pane_run::PaneHandle;
use crate::schedule_run::ScheduleHandle;
use crate::upstream::{Body, ProxyError, Upstream, forward, full};
use crate::version::{self, BuildId};
use crate::window;

/// How often the daemon checks that its code and its files are still its own.
pub const SWEEP_TICK: Duration = Duration::from_secs(5);
/// How often the daemon looks whether the watch tick is due; the tick keeps its own beat
/// (`WATCH_TICK_MS`).
const WATCH_POLL: Duration = Duration::from_secs(10);
const IDLE_CHECK: Duration = Duration::from_secs(30);
/// While streams are open, ask the upstream for its status this often: the TS server counts any
/// request as activity, and streams it no longer sees must not let it idle out.
const UPSTREAM_KEEPALIVE: Duration = Duration::from_secs(60);
/// How long a reply already in flight may take to flush once the daemon is going.
const DRAIN_GRACE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub struct Config {
    pub root: PathBuf,
    /// Names the files: `<stem>.sock` and `<stem>.pid` under the meta dir.
    pub stem: String,
    pub id: BuildId,
    pub pid: u32,
    pub uid: u32,
    pub runtime_dir: PathBuf,
    /// The TS server this daemon fronts; none means it answers alone, as a sidecar.
    pub upstream: Option<UpstreamConfig>,
    /// The file whose removal (an upgrade) tells the daemon to go; none never does.
    pub worker_file: Option<PathBuf>,
    /// The passes this daemon runs itself (see `ticker`); empty leaves them to the TS server.
    pub passes: Vec<ob_machine::pass::Name>,
    /// Starts `overbridge` for the watch tick; none leaves the tick to the sidebars.
    pub watch: Option<Vec<String>>,
}

#[derive(Debug, Clone)]
pub struct UpstreamConfig {
    /// Names its files: `<stem>.sock`, `<stem>.pid`.
    pub stem: String,
    /// argv that starts it again when it is down; empty means the daemon never does.
    pub start: Vec<String>,
}

impl Config {
    /// Reads `OVERBRIDGE_ROOT`, `OVERBRIDGE_VERSION`, `OVERBRIDGE_BUILD_TIME` and
    /// `XDG_RUNTIME_DIR`, as the TS server does.
    #[must_use]
    pub fn from_env(
        env: impl Fn(&str) -> Option<String>,
        stem: &str,
        pid: u32,
        uid: u32,
        tmp: &Path,
    ) -> Self {
        let root = ob_fs::resolve_root(
            env("OVERBRIDGE_ROOT").as_deref().map(OsStr::new),
            Path::new(&env("HOME").unwrap_or_default()),
        );
        Self {
            root,
            stem: stem.to_owned(),
            id: version::resolve_id(
                env("OVERBRIDGE_VERSION").as_deref(),
                env("OVERBRIDGE_BUILD_TIME").as_deref(),
            ),
            pid,
            uid,
            upstream: None,
            worker_file: None,
            passes: Vec::new(),
            watch: None,
            runtime_dir: env("XDG_RUNTIME_DIR")
                .filter(|item| !item.is_empty())
                .map_or_else(|| tmp.to_path_buf(), PathBuf::from),
        }
    }

    #[must_use]
    pub fn sock(&self) -> PathBuf {
        socket_path(&self.root, &self.stem, self.uid, &self.runtime_dir)
    }

    #[must_use]
    pub fn pid_file(&self) -> PathBuf {
        meta_dir(&self.root).join(format!("{}.pid", self.stem))
    }
}

/// A daemon that holds its pid file and has bound its socket, and has not yet served.
#[derive(Debug)]
pub struct Daemon {
    core: Arc<Core>,
    listener: UnixListener,
    sock: PathBuf,
    pid_file: PathBuf,
    bound_inode: Option<u64>,
    idle_check: Duration,
    idle_exit: Duration,
    ticker: Option<Arc<crate::ticker::Ticker>>,
    root: PathBuf,
    watch: Option<Arc<crate::watch_run::WatchTimer>>,
    /// The live stats export, when this daemon owns it and `perf.live-export` leaves it on.
    export: Option<Arc<crate::export_run::Live>>,
}

impl Daemon {
    /// `None` when a live daemon already holds the pid file: the caller exits 0.
    ///
    /// # Errors
    ///
    /// Returns `Err` when the meta dir cannot be created, the pid file cannot be taken, a stale
    /// socket cannot be removed, or the socket cannot be bound or chmodded.
    pub fn start(
        cfg: &Config,
        alive: impl Fn(u32) -> bool,
        now: SystemTime,
    ) -> anyhow::Result<Option<Self>> {
        fs::create_dir_all(meta_dir(&cfg.root)).context("create the meta dir")?;
        let pid_file = cfg.pid_file();

        if !take_pid_file(&pid_file, alive, cfg.pid, now).context("take the pid file")? {
            return Ok(None);
        }

        // the pid file is ours, so a socket still there is a crashed daemon's
        let sock = cfg.sock();
        if sock.exists() {
            fs::remove_file(&sock).context("remove the stale socket")?;
        }
        // umask is process-wide, so leave it; connecting needs write permission, which the default
        // mode already withholds from other users
        let listener =
            UnixListener::bind(&sock).with_context(|| format!("bind {}", sock.display()))?;
        fs::set_permissions(&sock, fs::Permissions::from_mode(0o600))
            .context("chmod the socket")?;

        let bound_inode = inode_of(&sock);
        let upstream = cfg.upstream.as_ref().map(|unit| {
            Upstream::new(
                socket_path(&cfg.root, &unit.stem, cfg.uid, &cfg.runtime_dir),
                meta_dir(&cfg.root).join(format!("{}.pid", unit.stem)),
                unit.start.clone(),
            )
        });
        let passes = owned_passes(&cfg.passes, crate::export_run::enabled(&cfg.root));
        version::log_start(&cfg.id, cfg.pid);
        let mut core = Core::new(cfg.id.clone(), cfg.pid, Instant::now(), upstream);
        if let Some(file) = &cfg.worker_file {
            core = core.with_worker_file(file.clone());
        }
        let machine = Arc::clone(core.machine());
        let tops = core.tops().clone();
        let lists = core.prlists().clone();
        lists.open(&meta_dir(&cfg.root));
        let core = Arc::new(core);
        let watch_core = Arc::clone(&core);
        Ok(Some(Self {
            core,
            listener,
            sock,
            pid_file,
            bound_inode,
            root: cfg.root.clone(),
            idle_check: IDLE_CHECK,
            idle_exit: IDLE_EXIT,
            watch: cfg.watch.clone().map(|shim| {
                Arc::new(crate::watch_run::WatchTimer::new(
                    crate::watch_run::WatchRunner {
                        fetched: Arc::default(),
                        meta: meta_dir(&cfg.root),
                        pid: cfg.pid,
                        shim,
                        machine,
                        lists,
                        tops,
                        core: Some(watch_core),
                    },
                ))
            }),
            export: passes
                .contains(&ob_machine::pass::Name::Export)
                .then(|| crate::export_run::Live::new(meta_dir(&cfg.root))),
            ticker: (!passes.is_empty()).then(|| {
                Arc::new(crate::ticker::Ticker {
                    root: cfg.root.clone(),
                    meta: meta_dir(&cfg.root),
                    owned: passes.clone(),
                    interval_ms: ob_machine::usage_record::interval_ms(
                        &cfg.root,
                        crate::providers::PROVIDERS.vocabulary(),
                    ),
                    caches: Arc::default(),
                })
            }),
        }))
    }

    #[must_use]
    pub const fn with_idle(mut self, check: Duration, exit: Duration) -> Self {
        self.idle_check = check;
        self.idle_exit = exit;
        self
    }

    #[must_use]
    pub fn core(&self) -> Arc<Core> {
        Arc::clone(&self.core)
    }

    /// True when nothing was asked for `idle_exit`, no connection or session is open and no schedule is declared.
    fn idle_expired(&self, conns: &JoinSet<()>) -> bool {
        let idle = self.core.idle_for(Instant::now()) >= self.idle_exit;
        if idle
            && conns.is_empty()
            && !sessions_busy(&self.core)
            && !lsp_busy(&self.core)
            && !chat_busy(&self.core)
            && !self.core.schedules().is_some_and(ScheduleHandle::declared)
        {
            tracing::info!("idle; exiting");
            return true;
        }
        false
    }

    /// Runs the merged-PR sweep when due; returns whether the daemon ends.
    fn sweep_beat(&self, tracker: &mut HoldTracker) -> bool {
        let over = self.sweep_over(tracker);
        crate::meter::summarize();
        // the pid file sits in the meta folder
        if let Some(meta) = self.pid_file.parent() {
            crate::meter::write_spend(meta);
        }

        if !over && let Some(sweeper) = self.core.sweep() {
            sweeper.tick();
        }
        if !over && let Some(keeper) = self.core.keep() {
            keeper.tick();
        }
        if !over && let Some(timer) = self.core.schedules() {
            timer.tick();
        }
        if !over && let Some(analytics) = self.core.analytics() {
            analytics.tick();
        }
        if !over {
            pane_tick(&self.core);
        }

        over
    }

    /// True when its code is gone or another start took its files.
    fn sweep_over(&self, tracker: &mut HoldTracker) -> bool {
        let current = tracker.observe(hold_of(
            read_pid(&self.pid_file),
            self.core.pid(),
            inode_of(&self.sock),
            self.bound_inode,
        ));
        let Some(why) = sweep_exit(self.core.worker_gone(), current) else {
            return false;
        };
        tracing::info!(why, "exiting");
        true
    }

    /// Ask the upstream for its status while streams are open, so it counts them as activity.
    fn keep_upstream_alive(&self) {
        if self.core.events().count() > 0 {
            let core = Arc::clone(&self.core);
            tokio::spawn(async move {
                let _answer = upstream_status(core.upstream()).await;
            });
        }
    }

    /// True when the beat ends the daemon.
    fn on_beat(
        &self,
        beat: Beat,
        conns: &JoinSet<()>,
        tracker: &mut HoldTracker,
        passes: &PassState,
    ) -> bool {
        match beat {
            Beat::Idle => return self.idle_expired(conns),
            Beat::Sweep => return self.sweep_beat(tracker),
            Beat::Keepalive => self.keep_upstream_alive(),
            Beat::Pass => {
                if let Some(item) = &self.ticker {
                    item.tick(
                        Arc::clone(&self.core),
                        &passes.busy,
                        &passes.last,
                        passes.epoch,
                    );
                }
            }
            Beat::Watch => {
                if let Some(entry) = &self.watch {
                    entry.poll();
                }
            }
            Beat::Export => {
                if let Some(first) = &self.export {
                    first.tick();
                }
            }
        }
        false
    }

    fn beats(&self) -> Beats {
        Beats {
            idle: tokio::time::interval(self.idle_check),
            keepalive: tokio::time::interval(UPSTREAM_KEEPALIVE),
            sweep: tokio::time::interval(SWEEP_TICK),
            pass: self
                .ticker
                .as_ref()
                .map(|_| delayed(ob_machine::pass::PASS_TICK)),
            watch: self.watch.as_ref().map(|_| delayed(WATCH_POLL)),
            export: self.export.as_ref().map(|_| delayed(crate::export::TICK)),
        }
    }

    /// Serve until `stop` resolves, the last GUI window closes, a client of a newer build replaces this daemon, or it sits
    /// idle; then give the files back only while they are still ours.
    pub async fn run(self, stop: impl Future<Output = ()>) {
        let mut beats = self.beats();
        let passes = PassState {
            busy: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            last: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            epoch: Instant::now(),
        };
        let mut conns: JoinSet<()> = JoinSet::new();
        let mut tracker = HoldTracker::default();
        let told = (Arc::clone(&self.core), self.root.clone());
        let mut stop = std::pin::pin!(told_to_leave(stop, told));
        let resume = tokio::spawn(resume_parked(Arc::clone(&self.core)));
        // the pid file sits in the meta folder
        let own_stats =
            crate::self_run::Recording::start(self.pid_file.parent(), self.core.events());

        loop {
            tokio::select! {
                () = &mut stop => break,
                // a finished connection is collected here, or the set never empties and the daemon
                // never goes idle
                Some(_done) = conns.join_next(), if !conns.is_empty() => {}
                beat = beats.next() => {
                    if self.on_beat(beat, &conns, &mut tracker, &passes) {
                        break;
                    }
                }
                accepted = self.listener.accept() => accept(accepted, &self.core, &mut conns),
            }
        }
        resume.abort();
        self.shut_down(conns, own_stats).await;
    }

    async fn shut_down(self, mut conns: JoinSet<()>, own_stats: crate::self_run::Recording) {
        let Self {
            core,
            listener,
            sock,
            pid_file,
            bound_inode,
            ticker,
            ..
        } = self;
        if let Some(item) = &ticker {
            item.retire();
        }
        core.drain();
        drop(listener);
        core.events().close_all();
        end_chats(&core).await;
        if let Some(sessions) = core.sessions() {
            sessions.detach_all();
        }
        // a daemon that lost its files has a successor fronting the same upstream: leave it running
        let ours = hold_of(
            read_pid(&pid_file),
            core.pid(),
            inode_of(&sock),
            bound_inode,
        ) == Hold::Held;
        stop_upstream(core.upstream(), ours);
        // the reply that told a client to go is still being written
        finish_replies(&mut conns).await;
        // after the drain, so the requests it answered are written too
        own_stats.stop().await;
        files::release(&sock, &pid_file, bound_inode, core.pid());
    }
}

fn accept(
    accepted: std::io::Result<(tokio::net::UnixStream, tokio::net::unix::SocketAddr)>,
    core: &Arc<Core>,
    conns: &mut JoinSet<()>,
) {
    match accepted {
        Ok((stream, _)) => {
            conns.spawn(serve_conn(TokioIo::new(stream), Arc::clone(core)));
        }
        Err(err) => tracing::warn!(error = %err, "accept failed"),
    }
}

async fn serve_conn(io: TokioIo<tokio::net::UnixStream>, core: Arc<Core>) {
    let svc = service_fn(move |req: Request<Incoming>| {
        let core = Arc::clone(&core);
        async move { Ok::<_, std::convert::Infallible>(respond(&core, req).await) }
    });
    if let Err(err) = http1::Builder::new()
        .keep_alive(false)
        .serve_connection(io, svc)
        .await
    {
        tracing::debug!(error = %err, "connection ended");
    }
}

pub(crate) fn reply(result: &Reply) -> Response<Body> {
    Response::builder()
        .status(result.status)
        .header("content-type", "application/json")
        .body(full(result.body.clone()))
        .unwrap_or_default()
}

/// The seq of the last frame a reconnecting client saw.
fn last_event_id(headers: &hyper::HeaderMap) -> Option<u64> {
    headers
        .get("last-event-id")?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()
}

async fn respond(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let now = Instant::now();
    let (method, path) = (req.method().clone(), req.uri().path().to_owned());
    let response = answered(core, req, now).await;
    // a stream is timed to its first byte
    crate::self_run::record(
        method.as_str(),
        &path,
        now.elapsed(),
        response.status().as_u16(),
    );

    response
}

async fn answered(core: &Arc<Core>, req: Request<Incoming>, now: Instant) -> Response<Body> {
    let found = route(core, req.method(), req.uri().path(), req.headers(), now);
    // held until this answer is made; `/status` does not list itself
    let _answering = (found != Route::Status).then(|| {
        core.in_flight()
            .enter(req.method().as_str(), req.uri().path(), now)
    });
    match found {
        Route::Reply(result) => reply(&result),
        Route::Status => reply(&Reply::json(
            200,
            &with_identity(core, now, upstream_status(core.upstream()).await),
        )),
        Route::Events => Response::builder()
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .header("connection", "keep-alive")
            .body(
                core.events()
                    .subscribe(HEARTBEAT, last_event_id(req.headers()))
                    .with_lease(
                        req.headers()
                            .contains_key(window::HEADER)
                            .then(|| core.windows().open()),
                    )
                    .map_err(|never| match never {})
                    .boxed_unsync(),
            )
            .unwrap_or_default(),
        Route::PrList => prlist(core, &req).await,
        taken @ (Route::Silence
        | Route::WorklistResult
        | Route::PrListResult
        | Route::TopResult) => posted(core, &taken, req).await,
        held @ (Route::PrListRows | Route::TopData) => held_rows(core, &held, req.uri().path()),
        item @ (Route::GhRead
        | Route::GhInvalidate
        | Route::PrContext
        | Route::PrChecks
        | Route::CiLogs
        | Route::Sweep
        | Route::Analytics
        | Route::History
        | Route::WatchExpire
        | Route::WatchWake
        | Route::AgentEnsure
        | Route::Action
        | Route::DiffView
        | Route::Lsp(_)
        | Route::Chat(_)) => item_route(core, &item, req).await,
        refreshing @ (Route::Worklist | Route::Top | Route::Perf | Route::View) => {
            refresh(core, &refreshing, req, now).await
        }
        Route::Session(call) => session(core, call, req).await,
        Route::Press => press(core, req.uri().path().to_owned()).await,
        Route::Proxy => proxy(core, req, now).await,
    }
}

/// `POST /button/press/<ws>/<repo>/<id>`. Its own task, so a client that goes away does not stop a
/// started press.
async fn press(core: &Arc<Core>, path: String) -> Response<Body> {
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.view()?;
        let tops = core.tops().all();
        Some(crate::button_run::answer(handle, core.events(), &path, tops).await)
    })
    .await
    .ok()
    .flatten();

    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "press aborted" }))),
    )
}

/// `POST /refresh/prlist/*`. Its own task, so a client that goes away does not stop the publish
/// after the read.
async fn prlist(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let (path, force) = (
        req.uri().path().to_owned(),
        crate::prlist_run::force_of(req.uri().query()),
    );
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.prlist()?;
        let base = core.top().map(|top| top.root().to_path_buf());
        let root = base.clone().filter(|root| crate::landed::enabled(root));
        let before = root
            .is_some()
            .then(|| core.prlists().rows(ob_gh::PrListKind::Prs));
        let reply = crate::prlist_run::answer(handle, core.events(), &path, force).await?;
        // a fresh read that no longer holds a workspace's PR open: refresh that workspace now
        if let (Some(_), Some(before)) = (root, before)
            && reply.status == 200
            && reply.body.contains("\"fresh\"")
        {
            let after = core.prlists().rows(ob_gh::PrListKind::Prs);
            let gone = crate::landed::landed(&before, &after);
            let landed = crate::landed::workspaces_of(core.tops(), &gone);
            crate::landed::kick(&core, landed);
        }
        if let Some(base) = base
            && path.ends_with("/prs")
            && reply.status == 200
            && reply.body.contains("\"fresh\"")
        {
            crate::automerge::kick(base, core.prlists().clone());
        }
        Some(reply)
    })
    .await
    .ok()
    .flatten();
    reply(
        &answered.unwrap_or_else(|| {
            Reply::json(500, &serde_json::json!({ "error": "refresh aborted" }))
        }),
    )
}

/// Whether an agent session still runs, which keeps the daemon up.
fn sessions_busy(core: &Core) -> bool {
    core.sessions()
        .is_some_and(crate::session_run::SessionHandle::busy)
}

/// Resolves when `stop` does, a client of a newer build drains the daemon, or the last window has closed and
/// everything else of `root` is stopped.
async fn told_to_leave(stop: impl Future<Output = ()>, (core, root): (Arc<Core>, PathBuf)) {
    tokio::select! {
        () = stop => {}
        () = core.drained() => {}
        () = closed(&core, &root) => {}
    }
}

/// Resolves once the last window has closed and everything is stopped.
async fn closed(core: &Arc<Core>, root: &Path) {
    loop {
        core.windows().all_closed(window::GRACE).await;
        if close_down(core, root).await {
            return;
        }
        // a window came back while the agents stopped: bring them back to it
        tokio::spawn(resume_parked(Arc::clone(core)));
    }
}

/// Resume parked `id` under its workspace's driver claim, as an ensure does: one the message stream took stays
/// parked, as does one that does not come back.
async fn resume_one(core: &Core, sessions: &crate::session_run::SessionHandle, id: &str) {
    let prefix = ob_pty::agent_id("");
    let ws = id.strip_prefix(prefix.as_str()).unwrap_or(id);
    let _driver = match core.chat() {
        Some(host) => Some(host.drivers.claim(ws).await),
        None => None,
    };
    if core.chat().is_none_or(|host| !host.chat.running(ws)) {
        let _stays_parked = sessions.resume(id).await;
    }
}

/// Bring back, for the first window, the agents the last one's close parked.
async fn resume_parked(core: Arc<Core>) {
    core.windows().opened().await;
    // the host is installed just after the socket serves
    while core.sessions().is_none() {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if let Some(sessions) = core.sessions() {
        sessions.restored().await;
        for id in sessions.parked() {
            resume_one(&core, sessions, &id).await;
        }
    }
}

/// A message-stream agent is obd's own child, so it ends with obd.
async fn end_chats(core: &Core) {
    if let Some(host) = core.chat() {
        host.chat.shutdown().await;
    }
}

/// Whether a message-stream session runs, which keeps the daemon up too.
fn chat_busy(core: &Core) -> bool {
    core.chat().is_some_and(|host| host.chat.busy())
}

/// Whether a language server runs, which keeps the daemon up like a session does.
fn lsp_busy(core: &Core) -> bool {
    core.lsp().is_some_and(crate::lsp_run::LspHandle::busy)
}

/// `/chat/<ws>/*` and `/view/chat/<ws>`. Its own task, so a client that goes away does not cut a
/// start or a stop short.
async fn chat(
    core: &Arc<Core>,
    call: &crate::chat_route::Call,
    req: Request<Incoming>,
) -> Response<Body> {
    let (core, call) = (Arc::clone(core), call.clone());
    let query = req.uri().query().unwrap_or_default().to_owned();
    let token = req
        .headers()
        .get(crate::chat_route::TOKEN_HEADER)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let Ok(bytes) = Limited::new(req.into_body(), crate::chat_route::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    let answered = tokio::spawn(async move {
        if let Some(sessions) = core.sessions() {
            sessions.restored().await;
        }
        let asked = crate::chat_route::Asked {
            query: &query,
            token: token.as_deref(),
            body: &bytes,
        };

        Some(crate::chat_route::answer(core.chat()?, core.sessions(), &call, asked).await)
    })
    .await
    .ok()
    .flatten();

    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "chat aborted" }))),
    )
}

/// `/lsp/*`. A query may wait for a server to start, so it runs on a blocking thread.
async fn lsp(
    core: &Arc<Core>,
    call: crate::lsp_route::Call,
    req: Request<Incoming>,
) -> Response<Body> {
    let Some(handle) = core.lsp().cloned() else {
        return reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        ));
    };
    let Ok(bytes) = Limited::new(req.into_body(), crate::lsp_route::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    let answered =
        tokio::task::spawn_blocking(move || crate::lsp_run::answer(&handle, call, &bytes)).await;

    reply(
        &answered.unwrap_or_else(|_| {
            Reply::json(500, &serde_json::json!({ "error": "lsp call aborted" }))
        }),
    )
}

/// `POST /agent/ensure/<ws>`: start the session of a workspace's agent or an orchestration tab, or
/// find it running. Its own task, so a client that goes away does not stop the start.
async fn agent_ensure(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let (core, name) = (Arc::clone(core), req.uri().path().to_owned());
    let Ok(bytes) = Limited::new(req.into_body(), crate::gh_run::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "body too large" }),
        ));
    };
    let answered = tokio::spawn(async move {
        let encoded = crate::agent_run::named(&name)?;
        core.sessions()?.restored().await;
        // one driver: a message-stream session already takes this workspace's inbox
        let _driver = match core.chat() {
            Some(host) => Some(host.drivers.claim(encoded).await),
            None => None,
        };
        if core.chat().is_some_and(|host| host.chat.running(encoded)) {
            let id = ob_pty::agent_id(encoded);

            return Some(Reply::json(
                200,
                &serde_json::json!({ "id": id, "started": false }),
            ));
        }

        Some(crate::agent_run::answer(core.sessions()?, core.view()?, encoded, &bytes).await)
    })
    .await
    .ok()
    .flatten();

    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "ensure aborted" }))),
    )
}

/// Whatever ends a workspace's sessions ends its message-stream one too.
async fn finish_replies(conns: &mut JoinSet<()>) {
    let finish = async { while conns.join_next().await.is_some() {} };
    if tokio::time::timeout(DRAIN_GRACE, finish).await.is_err() {
        tracing::warn!("connections still open after the grace period");
        // ended here, so none records after obd's stats are written
        conns.shutdown().await;
    }
}

async fn stop_chat_with(core: &Core, call: &crate::session_route::Call) {
    use crate::session_route::Call;
    let prefix = ob_pty::agent_id("");
    let ws = match call {
        Call::ReapWorkspace(ws) => Some(ws.as_str()),
        Call::Signal(id) | Call::Reap(id) => id.strip_prefix(prefix.as_str()),
        Call::Spawn | Call::List | Call::Attach(_) | Call::Input(_) | Call::Resize(_) => None,
    };
    if let Some((host, ws)) = core.chat().zip(ws) {
        host.chat.stop(ws).await;
    }
}

/// `/session/*`. Attach streams until the session ends or the client goes; the session stays either
/// way.
async fn session(
    core: &Arc<Core>,
    call: crate::session_route::Call,
    req: Request<Incoming>,
) -> Response<Body> {
    use crate::session_route::Call;
    let Some(handle) = core.sessions().cloned() else {
        return reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        ));
    };
    handle.restored().await;
    if let Call::Attach(id) = &call {
        return match crate::session_run::attach(&handle, id) {
            Ok(stream) => Response::builder()
                .header("content-type", "application/octet-stream")
                .header("cache-control", "no-cache")
                .body(stream.map_err(|never| match never {}).boxed_unsync())
                .unwrap_or_default(),
            Err(result) => reply(&result),
        };
    }
    let Ok(bytes) = Limited::new(req.into_body(), crate::session_route::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    let core = Arc::clone(core);
    // its own task: a client that goes away must not leave the chat stopped and the terminal running
    let answered = tokio::spawn(async move {
        stop_chat_with(&core, &call).await;
        crate::session_run::answer(&handle, &call, &bytes)
    })
    .await;

    reply(&answered.unwrap_or_else(|_| {
        Reply::json(500, &serde_json::json!({ "error": "session call aborted" }))
    }))
}

async fn posted(core: &Arc<Core>, route: &Route, req: Request<Incoming>) -> Response<Body> {
    if matches!(route, Route::Silence) {
        return silence(core, req).await;
    }

    if matches!(route, Route::PrListResult) {
        return prlist_result(core, req).await;
    }

    if matches!(route, Route::TopResult) {
        return top_result(core, req).await;
    }

    worklist_result(core, req).await
}

fn held_rows(core: &Core, route: &Route, path: &str) -> Response<Body> {
    if matches!(route, Route::TopData) {
        return top_data(core, path);
    }

    prlist_rows(core, path)
}

fn prlist_rows(core: &Core, path: &str) -> Response<Body> {
    crate::prlist_store::view_kind(path).map_or_else(
        || {
            reply(&Reply::json(
                404,
                &serde_json::json!({ "error": "not found" }),
            ))
        },
        |kind| reply(&core.prlists().view_reply(kind)),
    )
}

fn top_data(core: &Core, path: &str) -> Response<Body> {
    crate::top_store::view_path(path).map_or_else(
        || {
            reply(&Reply::json(
                404,
                &serde_json::json!({ "error": "not found" }),
            ))
        },
        |view| reply(&core.tops().view_reply(&view)),
    )
}

async fn top_result(core: &Core, req: Request<Incoming>) -> Response<Body> {
    let path = req.uri().path().to_owned();
    let body = Limited::new(req.into_body(), crate::top_store::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes);
    let (Some(ws), Ok(bytes)) = (crate::top_store::result_ws(&path), body) else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };

    reply(&core.tops().result(ws, &bytes, core.events()))
}

async fn prlist_result(core: &Core, req: Request<Incoming>) -> Response<Body> {
    let kind = crate::prlist_store::result_kind(req.uri().path());
    let body = Limited::new(req.into_body(), crate::prlist_store::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes);
    let (Some(kind), Ok(bytes)) = (kind, body) else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };

    reply(&core.prlists().result(kind, &bytes, core.events()))
}

async fn worklist_result(core: &Core, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), crate::worklist_store::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };

    reply(&core.worklist_store().result(&bytes, core.events()))
}

/// `POST /refresh/silence`: the mention scan of a list of URLs. Its own task, like the PR list
/// refresh.
async fn silence(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), crate::silence_run::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.silence()?;
        Some(crate::silence_run::answer(handle, &bytes).await)
    })
    .await
    .ok()
    .flatten();
    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "scan aborted" }))),
    )
}

/// `POST /v1/action`: run a forwarded mutation once per idempotency key and publish its end.
async fn action(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), ob_action::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    // a stop signalled before an earlier server's sessions are taken over would find none
    if let Some(sessions) = core.sessions() {
        sessions.restored().await;
    }
    let held = Arc::clone(core);
    let answered = tokio::task::spawn_blocking(move || {
        let handle = held.actions()?;
        let (done, key) = crate::action_run::answer(handle, &bytes);
        if let Some(key) = key {
            held.events().publish(&key);
        }
        Some(done)
    })
    .await
    .ok()
    .flatten();
    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "action aborted" }))),
    )
}

async fn actions(core: &Arc<Core>, route: &Route, req: Request<Incoming>) -> Response<Body> {
    if let Route::Chat(call) = route {
        chat(core, call, req).await
    } else if matches!(route, Route::Action) {
        action(core, req).await
    } else if matches!(route, Route::AgentEnsure) {
        agent_ensure(core, req).await
    } else {
        diff_view(core, &req).await
    }
}

/// `GET /view/local/<ws>`: what a removal of the workspace would lose.
async fn local_view(
    handle: &crate::diff_run::DiffHandle,
    gh: Option<&crate::gh_run::GhHandle>,
    ws: &str,
) -> Reply {
    crate::local_run::answer(handle.root().to_path_buf(), ws, gh).await
}

/// `GET /view/diff/<ws>`: the diff of a workspace's repo folders.
async fn diff_view(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let (path, query) = (req.uri().path(), req.uri().query());
    let diff = core.diffs().zip(crate::diff_run::diff_of(path));
    let local = core.diffs().zip(crate::local_run::local_of(path));
    let menu = core.diffs().zip(crate::menu_run::menu_of(path));
    let panel = core.diffs().zip(crate::diff_panel_run::panel_of(path));
    if let Some((handle, ws)) = diff {
        let rkyv = crate::diff_run::wants_rkyv(req.headers(), core.stamp().as_deref());
        return crate::diff_run::answer(handle, ws, query, rkyv).await;
    }
    let answered = if let Some((handle, ws)) = panel {
        crate::diff_panel_run::answer(handle, ws).await
    } else if let Some((handle, ws)) = local {
        local_view(handle, core.gh(), ws).await
    } else if let Some((handle, ws)) = menu {
        crate::menu_run::answer(handle.root().to_path_buf(), ws).await
    } else {
        providers_or_other(core, path, query).await
    };
    reply(&answered)
}

async fn providers_or_other(core: &Core, path: &str, query: Option<&str>) -> Reply {
    match core.diffs().zip(crate::providers_run::providers_of(path)) {
        Some((handle, (ws, repo))) => providers_view(handle, ws, repo).await,
        None => other_view(core, path, query).await,
    }
}

/// `GET /view/providers/<ws>/<repo>`. It reads files and runs git, so on a blocking thread.
async fn providers_view(
    handle: &crate::diff_run::DiffHandle,
    ws: ob_ids::WorkspaceName,
    repo: ob_ids::RepoName,
) -> Reply {
    let root = handle.root().to_path_buf();
    let answered =
        tokio::task::spawn_blocking(move || crate::providers_run::answer(&root, &ws, &repo)).await;

    answered.unwrap_or_else(|_| {
        Reply::json(
            500,
            &serde_json::json!({ "error": "providers read aborted" }),
        )
    })
}

/// The views read by a query: a PR's diff and a ticket.
async fn queried_view(core: &Core, path: &str, query: Option<&str>) -> Option<Reply> {
    match path {
        crate::pr_diff_run::PATH => Some(crate::pr_diff_run::answer(core.pr_diff()?, query).await),
        crate::ticket_run::PATH => {
            Some(crate::ticket_run::answer(core.tickets()?, core.gh(), query).await)
        }
        _ => None,
    }
}

async fn other_view(core: &Core, path: &str, query: Option<&str>) -> Reply {
    if let Some(reply) = queried_view(core, path, query).await {
        reply
    } else if let Some((handle, ws)) = core
        .pr_diff()
        .zip(path.strip_prefix(crate::finished_diff_run::PREFIX))
    {
        crate::finished_diff_run::answer(handle, ws).await
    } else if let Some(handle) = core
        .pr_diff()
        .filter(|_| path == crate::pr_threads_run::PATH)
    {
        crate::pr_threads_run::answer(handle, query).await
    } else if let Some(handle) = core.diffs().filter(|_| path == crate::thread_run::PATH) {
        crate::thread_run::answer(handle.root().to_path_buf()).await
    } else {
        Reply::json(404, &serde_json::json!({ "error": "not found" }))
    }
}

async fn local_read(core: &Core, route: &Route, req: Request<Incoming>) -> Response<Body> {
    if matches!(route, Route::History) {
        return history(core, req).await;
    }
    let found = if matches!(route, Route::Analytics) {
        match core.analytics() {
            Some(analytics) => Some(analytics.read().await),
            None => None,
        }
    } else {
        core.sweep().map(crate::sweep_run::SweepHandle::reply)
    };
    reply(&found.unwrap_or_else(|| Reply::json(404, &serde_json::json!({ "error": "not found" }))))
}

async fn history(core: &Core, req: Request<Incoming>) -> Response<Body> {
    let Some(analytics) = core.analytics().cloned() else {
        return reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        ));
    };
    let Ok(bytes) = Limited::new(req.into_body(), crate::history_run::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    let tops = core.tops().clone();
    // its own task, so a client that goes away does not stop a read others wait on
    let answered = tokio::spawn(crate::history_run::shared(analytics, bytes.to_vec(), tops)).await;

    reply(&answered.unwrap_or_else(|_| {
        Reply::json(500, &serde_json::json!({ "error": "history call aborted" }))
    }))
}

async fn pr_read(core: &Arc<Core>, route: &Route, req: &Request<Incoming>) -> Response<Body> {
    if matches!(route, Route::PrChecks) {
        pr_checks(core, req).await
    } else {
        pr_context(core, req).await
    }
}

async fn item_route(core: &Arc<Core>, route: &Route, req: Request<Incoming>) -> Response<Body> {
    match route {
        Route::GhInvalidate => gh_invalidate(core, &req).await,
        Route::PrContext | Route::PrChecks => pr_read(core, route, &req).await,
        Route::CiLogs => ci_logs(core, req).await,
        Route::WatchExpire => watch_expire(core),
        Route::WatchWake => watch_wake(core).await,
        Route::Sweep | Route::Analytics | Route::History => local_read(core, route, req).await,
        Route::GhRead => gh_read(core, req).await,
        Route::Action | Route::DiffView | Route::AgentEnsure | Route::Chat(_) => {
            actions(core, route, req).await
        }
        Route::Lsp(call) => lsp(core, *call, req).await,
        Route::Reply(_)
        | Route::Status
        | Route::Events
        | Route::PrList
        | Route::Silence
        | Route::Worklist
        | Route::WorklistResult
        | Route::PrListRows
        | Route::PrListResult
        | Route::TopData
        | Route::TopResult
        | Route::Top
        | Route::Perf
        | Route::View
        | Route::Press
        | Route::Session(_)
        | Route::Proxy => reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        )),
    }
}

/// `POST /watch/expire`: the open-PR list counts as old.
fn watch_expire(core: &Core) -> Response<Body> {
    core.prlist().map_or_else(
        || {
            reply(&Reply::json(
                404,
                &serde_json::json!({ "error": "not found" }),
            ))
        },
        |list| reply(&crate::watch_route::expire(list)),
    )
}

/// `POST /watch/wake`: the next watch tick is due now.
async fn watch_wake(core: &Core) -> Response<Body> {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();

    match core.wake() {
        Some(waker) => reply(&crate::watch_route::wake(waker, now).await),
        None => reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        )),
    }
}

/// `POST /gh/read`: a request for items, lists or searches through the item store. Its own task,
/// like the other reads.
async fn gh_read(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), crate::gh_run::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "body must be a JSON request" }),
        ));
    };
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.gh()?;
        Some(crate::gh_run::answer_read(handle, &bytes).await)
    })
    .await
    .ok()
    .flatten();
    reply(
        &answered
            .unwrap_or_else(|| Reply::json(500, &serde_json::json!({ "error": "read aborted" }))),
    )
}

/// `GET /pr-context?repo=&pr=[&fresh=1]`. Its own task, so a client that goes away does not stop a
/// build others wait on.
async fn pr_context(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let query = req.uri().query().map(str::to_owned);
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.context()?;
        Some(crate::context_run::answer(handle, query.as_deref()).await)
    })
    .await
    .ok()
    .flatten();
    reply(&answered.unwrap_or_else(|| {
        Reply::json(500, &serde_json::json!({ "error": "context read aborted" }))
    }))
}

/// The views answered from what the daemon itself holds; the outer none for any other view.
async fn live_view_reply(core: &Core, rest: &str) -> Option<Option<Reply>> {
    match rest {
        crate::apps_usage::KEY => Some(crate::apps_usage::reply(core).await),
        crate::view_run::COMPONENTS => Some(components_reply(core).await),
        "machine" => Some(Some(Reply::json(200, &core.machine().view()))),
        _ => match rest.strip_prefix(crate::checkout_view::PREFIX) {
            Some(repo) => Some(crate::checkout_view::reply(core, repo).await),
            None => None,
        },
    }
}

async fn components_reply(core: &Core) -> Option<Reply> {
    crate::view_run::components(core.view()?, core.identity(Instant::now())).await
}

async fn view_reply(core: &Core, path: &str, query: Option<&str>) -> Option<Reply> {
    let rest = crate::view_run::view_of(path)?;

    if let Some(answered) = live_view_reply(core, rest).await {
        return answered;
    }
    if let Some(found) = crate::perf_view::sample_reply(core.usage(), rest) {
        return Some(found);
    }
    if crate::perf_view::claims(rest) {
        return crate::perf_view::answer(core.perf()?, core.events(), rest).await;
    }
    let scope = match crate::worklist_store::scope_of(query) {
        Ok(scope) => scope,
        Err(refused) => return Some(refused),
    };
    if rest == "worklist/rows" {
        return rows_reply(core, scope).await;
    }
    cached_view(core, rest, scope).await
}

/// Off the async worker: the served rows read the user's answers from disk.
async fn rows_reply(core: &Core, scope: Option<Scope>) -> Option<Reply> {
    let stores = core.worklist_stores().clone();

    tokio::task::spawn_blocking(move || stores.rows_reply(scope))
        .await
        .ok()
}

async fn cached_view(core: &Core, rest: &str, scope: Option<Scope>) -> Option<Reply> {
    let stores = core.worklist_stores().clone();
    let held = tokio::task::spawn_blocking(move || stores.rows(scope))
        .await
        .ok()
        .flatten();
    let lists = core.prlists().lists();
    let tops = core.tops().all();
    // decorators keep one record per list, so a scoped view would rerun them against the configured one
    let listed = crate::view_run::Listed {
        rows: held,
        decorate: scope.is_none(),
        chats: core.chat().map_or_default(|host| host.chat.live()),
    };
    let answered =
        crate::view_run::answer(core.view()?, rest.to_owned(), listed, lists, tops).await?;
    let prompts = core
        .chat()
        .filter(|_| rest == "requests")
        .map(|host| crate::chat_prompts::rows(host.chat.permissions()));
    let answered = match prompts {
        Some(prompts) => crate::view_run::with_prompts(answered, &prompts),
        None => answered,
    };
    let restore = core
        .sessions()
        .filter(|_| rest == "sidebar")
        .and_then(crate::session_run::SessionHandle::restoring);

    Some(match restore {
        Some(restore) => crate::view_run::with_restore(answered, &restore),
        None => answered,
    })
}

/// Start a turn of the sidebar's duties, unless one still runs.
fn pane_tick(core: &Arc<Core>) {
    let Some(pane) = core.pane().filter(|pane| pane.begin()).cloned() else {
        return;
    };
    let core = Arc::clone(core);

    tokio::spawn(async move {
        pane_turn(&core, &pane).await;
        pane.done();
    });
}

/// The duties over the served sidebar view.
async fn pane_turn(core: &Core, pane: &PaneHandle) {
    // taken before the view, which may then hold more than this names, never less
    let held = Some(core.tops().all().into_keys().collect());
    let view = cached_view(core, "sidebar", None)
        .await
        .filter(|reply| reply.status == 200)
        .and_then(|reply| serde_json::from_str::<ob_proto::gui::Sidebar>(&reply.body).ok());
    let Some(view) = view else {
        return;
    };
    let pane = pane.clone();

    let _turn = tokio::task::spawn_blocking(move || {
        crate::meter::tally("pane", || pane.run(&view, held.as_ref()));
    })
    .await;
}

async fn top_reply(core: &Core, path: &str, query: Option<&str>) -> Option<Reply> {
    crate::top_run::answer(core.top()?, core.events(), path, query).await
}

async fn perf_reply(core: &Core, query: Option<&str>) -> Option<Reply> {
    Some(crate::perf_run::answer(core.perf()?, core.events(), query).await)
}

async fn worklist_reply(core: &Core, query: Option<&str>) -> Option<Reply> {
    let force = crate::prlist_run::force_of(query);

    let scope = match crate::worklist_store::scope_of(query) {
        Ok(scope) => scope,
        Err(refused) => return Some(refused),
    };
    let store = core.worklist_stores().of(scope);

    crate::worklist_run::answer(core.worklist()?, store, core.events(), scope, force).await
}

/// None leaves the route to the TS server.
async fn refreshed(core: &Core, route: &Route, path: &str, query: Option<&str>) -> Option<Reply> {
    if matches!(route, Route::Top) {
        return top_reply(core, path, query).await;
    }
    if matches!(route, Route::Perf) {
        return perf_reply(core, query).await;
    }
    if matches!(route, Route::View) {
        return view_reply(core, path, query).await;
    }

    worklist_reply(core, query).await
}

/// The 202 an `async=1` refresh answers at once.
fn queued(
    route: &Route,
    path: &str,
    query: Option<&str>,
    perf_error: Option<String>,
) -> Option<Reply> {
    let name = if matches!(route, Route::Top) && crate::top_run::is_async(query) {
        path.rsplit('/').next()?
    } else if matches!(route, Route::Perf) && crate::perf_run::is_async(query) {
        "perf"
    } else {
        return None;
    };

    let mut body = serde_json::json!({ "queued": name });
    if let Some(error) = perf_error.filter(|_| name == "perf")
        && let Some(fields) = body.as_object_mut()
    {
        fields.insert("error".to_owned(), error.into());
    }

    Some(Reply::json(202, &body))
}

/// `POST /refresh/worklist`, `/refresh/top/<ws>` and `/refresh/perf`: rebuild a cache, or hand what
/// obd does not read to the TS server. Its own task, so a client that goes away does not stop the
/// publish after the read; `async=1` answers 202 at once and lets it run on.
async fn refresh(
    core: &Arc<Core>,
    route: &Route,
    req: Request<Incoming>,
    now: Instant,
) -> Response<Body> {
    let path = req.uri().path().to_owned();
    let query = req.uri().query().map(str::to_owned);
    crate::worklist_store::warm(core, &path);
    let (task, kind) = (Arc::clone(core), route.clone());
    let (task_path, task_query) = (path.clone(), query.clone());
    let work =
        tokio::spawn(
            async move { refreshed(&task, &kind, &task_path, task_query.as_deref()).await },
        );

    let failed = core
        .perf()
        .and_then(crate::perf_run::PerfHandle::last_error);
    if let Some(accepted) = queued(route, &path, query.as_deref(), failed) {
        return reply(&accepted);
    }

    match work.await.ok().flatten() {
        Some(done) => reply(&done),
        None => proxy(core, req, now).await,
    }
}

/// `POST /ci/logs`: a failed job's or run's trimmed log. Its own task, like the other reads.
async fn ci_logs(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), crate::gh_run::BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "body must be a JSON request" }),
        ));
    };
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.ci()?;
        Some(crate::ci_run::answer(handle, core.batch(), &bytes).await)
    })
    .await
    .ok()
    .flatten();
    reply(
        &answered.unwrap_or_else(|| {
            Reply::json(500, &serde_json::json!({ "error": "log read aborted" }))
        }),
    )
}

/// `GET /pr-checks?repo=&pr=[&head=]`. Its own task, so a client that goes away does not stop a
/// call others wait on.
async fn pr_checks(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let query = req.uri().query().map(str::to_owned);
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.batch()?;
        Some(crate::batch_run::answer(handle, query.as_deref()).await)
    })
    .await
    .ok()
    .flatten();
    reply(&answered.unwrap_or_else(|| {
        Reply::json(500, &serde_json::json!({ "error": "checks read aborted" }))
    }))
}

/// `POST /gh/invalidate?repo=&ws=&numbers=`: drop what a write may have changed.
async fn gh_invalidate(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let query = req.uri().query().map(str::to_owned);
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.gh()?;
        let reply = crate::gh_run::answer_invalidate(handle, query.as_deref()).await;
        // a gh write for a workspace may have merged or closed its PR: refresh its card now
        if let Some(ws) = query.as_deref().and_then(crate::landed::ws_of)
            && let Some(top) = core.top()
            && crate::landed::enabled(top.root())
            && crate::landed::write_due(top.age_ms(&ws))
        {
            if let Some(list) = core.prlist() {
                list.expire(ob_gh::PrListKind::Prs);
            }
            crate::landed::kick(&core, vec![ws]);
        }
        Some(reply)
    })
    .await
    .ok()
    .flatten();
    reply(&answered.unwrap_or_else(|| {
        Reply::json(500, &serde_json::json!({ "error": "invalidation aborted" }))
    }))
}

async fn proxy(core: &Core, req: Request<Incoming>, now: Instant) -> Response<Body> {
    let Some(up) = core.upstream() else {
        return reply(&Reply::json(
            404,
            &serde_json::json!({ "error": "not found" }),
        ));
    };
    match forward(up.sock(), req).await {
        Ok(resp) => resp.map(BodyExt::boxed_unsync),
        Err(err) => {
            if matches!(err, ProxyError::Unavailable(_)) {
                // nothing listens: bring the server back (throttled); this caller falls back to its
                // own path
                up.start_if_due(now);
            }
            reply(&Reply::json(
                502,
                &serde_json::json!({ "error": err.to_string() }),
            ))
        }
    }
}
#[cfg(test)]
#[path = "daemon_tests.rs"]
mod tests;

/// `GET /status`: the daemon's status with its identity (protocol, start time, executable) over it.
fn with_identity(
    core: &Core,
    now: Instant,
    upstream: Option<serde_json::Value>,
) -> serde_json::Value {
    let mut body = core.status(now, upstream);
    if let (Some(map), serde_json::Value::Object(extra)) =
        (body.as_object_mut(), core.identity(now))
    {
        map.extend(extra);
    }
    if let Some(map) = body.as_object_mut() {
        map.insert("rssBytes".into(), ob_proc::io::rss_bytes().into());
        map.insert("inFlight".into(), core.in_flight().list(now));
    }
    body
}
