//! Start, serve and exit: the pid-file lock, the bound socket and the loop between them.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Context as _;
use bytes::Bytes;
use http_body_util::{BodyExt, Empty, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::UnixListener;
use tokio::task::JoinSet;

use crate::events::HEARTBEAT;
use crate::files::{
    Hold, HoldTracker, hold_of, inode_of, meta_dir, read_pid, release_files, socket_path,
    take_pid_file,
};
use crate::handler::{Core, IDLE_EXIT, Reply, Route, route};
use crate::upstream::{Body, ProxyError, Upstream, forward, full};
use crate::version::{BuildId, parse_build_time, resolve_version};

/// How often the daemon checks that its code and its files are still its own.
pub const SWEEP_TICK: Duration = Duration::from_secs(5);
/// How often the daemon looks whether the watch tick is due; the tick itself runs on the watch's own beat (`WATCH_TICK_MS`).
const WATCH_POLL: Duration = Duration::from_secs(10);
/// How often the idle check runs.
const IDLE_CHECK: Duration = Duration::from_secs(30);
/// While streams are open, ask the upstream for its status this often: the TS server counts any request as activity, and
/// the streams it no longer sees must not let it idle out under them.
const UPSTREAM_KEEPALIVE: Duration = Duration::from_secs(60);
/// How long a reply already in flight may take to flush once the daemon is going.
const DRAIN_GRACE: Duration = Duration::from_secs(5);

/// Everything a daemon reads from its surroundings.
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
    /// The passes this daemon runs itself (see `ticker`); empty leaves them all to the TS server.
    pub passes: Vec<crate::pass::PassName>,
    /// The command that starts `overbridge`, when this daemon runs the watch tick itself; none leaves it to the sidebars.
    pub watch: Option<Vec<String>>,
}

/// The TS server behind the daemon.
#[derive(Debug, Clone)]
pub struct UpstreamConfig {
    /// Names its files: `<stem>.sock`, `<stem>.pid`.
    pub stem: String,
    /// argv that starts it again when it is down; empty means the daemon never does.
    pub start: Vec<String>,
}

impl Config {
    /// From the environment (`OVERBRIDGE_ROOT`, `OVERBRIDGE_VERSION`, `OVERBRIDGE_BUILD_TIME`, `XDG_RUNTIME_DIR`), the way the TS server reads it.
    #[must_use]
    pub fn from_env(
        env: impl Fn(&str) -> Option<String>,
        stem: &str,
        pid: u32,
        uid: u32,
        tmp: &Path,
    ) -> Self {
        let root = env("OVERBRIDGE_ROOT")
            .or_else(|| env("WS_ROOT"))
            .map_or_else(
                || PathBuf::from(env("HOME").unwrap_or_default()).join("workspaces"),
                PathBuf::from,
            );
        let root = fs::canonicalize(&root).unwrap_or(root);
        Self {
            root,
            stem: stem.to_owned(),
            id: BuildId {
                version: resolve_version(env("OVERBRIDGE_VERSION").as_deref()),
                build_time: parse_build_time(env("OVERBRIDGE_BUILD_TIME").as_deref()),
            },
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
    watch: Option<Arc<crate::watch_run::WatchTimer>>,
    /// The live stats export, when this daemon owns it and `perf.live-export` leaves it on.
    export: Option<Arc<crate::export_run::Live>>,
}

impl Daemon {
    /// Take the pid file and bind the socket. `None` when a live daemon already holds the pid file: the caller exits 0.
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
        // umask is process-wide, so it is not touched here; connecting needs write permission, which the default mode already withholds from other users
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
        let mut core = Core::new(cfg.id.clone(), cfg.pid, Instant::now(), upstream);
        if let Some(file) = &cfg.worker_file {
            core = core.with_worker_file(file.clone());
        }
        Ok(Some(Self {
            core: Arc::new(core),
            listener,
            sock,
            pid_file,
            bound_inode,
            idle_check: IDLE_CHECK,
            idle_exit: IDLE_EXIT,
            watch: cfg.watch.clone().map(|shim| {
                Arc::new(crate::watch_run::WatchTimer::new(
                    crate::watch_run::WatchRunner {
                        meta: meta_dir(&cfg.root),
                        pid: cfg.pid,
                        shim,
                    },
                ))
            }),
            export: passes
                .contains(&crate::pass::PassName::Export)
                .then(|| crate::export_run::Live::new(meta_dir(&cfg.root), cfg.pid)),
            ticker: (!passes.is_empty()).then(|| {
                Arc::new(crate::ticker::Ticker {
                    root: cfg.root.clone(),
                    meta: meta_dir(&cfg.root),
                    owned: passes.clone(),
                    pid: cfg.pid,
                    interval_ms: crate::usage_record::interval_ms(&cfg.root),
                    caches: Arc::default(),
                })
            }),
        }))
    }

    /// How often the idle check runs and how long without a request counts as idle.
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

    /// Serve until `stop` resolves, a client of a newer build replaces this daemon, or it sits idle; then give the
    /// files back only while they are still ours.
    pub async fn run(self, stop: impl Future<Output = ()>) {
        let Self {
            core,
            listener,
            sock,
            pid_file,
            bound_inode,
            idle_check,
            idle_exit,
            ticker,
            watch,
            export,
        } = self;
        let mut conns = JoinSet::new();
        let mut idle = tokio::time::interval(idle_check);
        let mut keepalive = tokio::time::interval(UPSTREAM_KEEPALIVE);
        let mut sweep = tokio::time::interval(SWEEP_TICK);
        let mut pass_tick = delayed(crate::pass::PASS_TICK);
        let mut watch_tick = delayed(WATCH_POLL);
        let mut export_tick = delayed(crate::export::TICK);
        let pass_busy = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let pass_last = Arc::new(std::sync::Mutex::new(std::collections::HashMap::new()));
        let pass_epoch = Instant::now();
        let mut tracker = HoldTracker::default();
        tokio::pin!(stop);

        loop {
            tokio::select! {
                () = &mut stop => break,
                () = core.drained() => break,
                _ = idle.tick() => {
                    if core.idle_for(Instant::now()) >= idle_exit && conns.is_empty() && !sessions_busy(&core) {
                        tracing::info!("idle; exiting");
                        break;
                    }
                }
                // a finished connection is collected here, or the set never empties and the daemon never goes idle
                Some(_done) = conns.join_next(), if !conns.is_empty() => {}
                _ = sweep.tick() => {
                    let current = tracker.observe(hold_of(read_pid(&pid_file), core.pid(), inode_of(&sock), bound_inode));
                    if let Some(why) = sweep_exit(core.worker_gone(), current) {
                        tracing::info!(why, "exiting");
                        break;
                    }
                }
                _ = pass_tick.tick(), if ticker.is_some() => {
                    if let Some(item) = &ticker {
                        item.tick(&pass_busy, &pass_last, pass_epoch);
                    }
                }
                _ = watch_tick.tick(), if watch.is_some() => {
                    if let Some(entry) = &watch {
                        entry.poll();
                    }
                }
                _ = export_tick.tick(), if export.is_some() => {
                    if let Some(first) = &export {
                        first.tick();
                    }
                }
                _ = keepalive.tick() => {
                    if core.events().count() > 0 {
                        let core = Arc::clone(&core);
                        tokio::spawn(async move { let _answer = upstream_status(&core).await; });
                    }
                }
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => {
                        let core = Arc::clone(&core);
                        conns.spawn(serve_conn(TokioIo::new(stream), core));
                    }
                    Err(err) => tracing::warn!(error = %err, "accept failed"),
                },
            }
        }

        if let Some(item) = &ticker {
            item.retire();
        }
        if let Some(entry) = &watch {
            entry.retire();
        }
        core.drain();
        drop(listener);
        core.events().close_all();
        // a daemon that lost its files has a successor fronting the same upstream: leave it running
        let ours = hold_of(
            read_pid(&pid_file),
            core.pid(),
            inode_of(&sock),
            bound_inode,
        ) == Hold::Held;
        if let Some(up) = core.upstream().filter(|_| ours) {
            // the server behind a daemon that is going has no front, and the next start brings up both
            if up.stop() {
                tracing::info!("asked the upstream to exit");
            }
        }
        // the reply that told a client to go is still being written
        let finish = async { while conns.join_next().await.is_some() {} };
        if tokio::time::timeout(DRAIN_GRACE, finish).await.is_err() {
            tracing::warn!("connections still open after the grace period");
        }
        release_files(&sock, &pid_file, bound_inode, core.pid());
    }
}

/// The passes this daemon holds in its marker: the export only while `perf.live-export` leaves it on, since the TS server
/// stands down for any pass the marker names.
#[must_use]
fn owned_passes(asked: &[crate::pass::PassName], live_export: bool) -> Vec<crate::pass::PassName> {
    asked
        .iter()
        .copied()
        .filter(|item| live_export || *item != crate::pass::PassName::Export)
        .collect()
}

/// Why the sweep tick ends the daemon, if it does: its code is gone, or another start took its pid file or socket.
#[must_use]
fn sweep_exit(worker_gone: bool, hold: Hold) -> Option<&'static str> {
    if worker_gone {
        return Some("daemon code was removed by an upgrade");
    }
    match hold {
        Hold::Held => None,
        Hold::PidTaken => Some("lost the pid file to another start"),
        Hold::SocketReplaced => Some("lost the socket to another start"),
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

fn reply(result: &Reply) -> Response<Body> {
    Response::builder()
        .status(result.status)
        .header("content-type", "application/json")
        .body(full(result.body.clone()))
        .unwrap_or_default()
}

/// How long `/status` waits for the upstream's counters before answering with its own alone.
const STATUS_UPSTREAM_WAIT: Duration = Duration::from_secs(1);
/// `/events/publish` bodies are one key.
const PUBLISH_BODY_MAX: usize = 4096;
/// The upstream's `/status` is a few KiB of counters.
const STATUS_BODY_MAX: usize = 1 << 20;

async fn respond(core: &Arc<Core>, req: Request<Incoming>) -> Response<Body> {
    let now = Instant::now();
    match route(core, req.method(), req.uri().path(), req.headers(), now) {
        Route::Reply(result) => reply(&result),
        Route::Status => reply(&Reply::json(
            200,
            &core.status(now, upstream_status(core).await),
        )),
        Route::Events => Response::builder()
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-cache")
            .header("connection", "keep-alive")
            .body(
                core.events()
                    .subscribe(HEARTBEAT)
                    .map_err(|never| match never {})
                    .boxed_unsync(),
            )
            .unwrap_or_default(),
        Route::Publish => publish(core, req).await,
        Route::PrList => prlist(core, &req).await,
        Route::Silence => silence(core, req).await,
        Route::Session(call) => session(core, call, req).await,
        Route::Proxy => proxy(core, req, now).await,
    }
}

/// `POST /refresh/prlist/*` read in obd. Its own task, so a client that goes away does not stop the publish that follows the read.
async fn prlist(core: &Arc<Core>, req: &Request<Incoming>) -> Response<Body> {
    let (path, force) = (
        req.uri().path().to_owned(),
        crate::prlist_run::force_of(req.uri().query()),
    );
    let core = Arc::clone(core);
    let answered = tokio::spawn(async move {
        let handle = core.prlist()?;
        crate::prlist_run::answer(handle, core.events(), &path, force).await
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
/// A ticker that skips missed beats instead of bursting to catch up.
fn delayed(period: Duration) -> tokio::time::Interval {
    let mut tick = tokio::time::interval(period);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    tick
}

fn sessions_busy(core: &Core) -> bool {
    core.sessions()
        .is_some_and(crate::session_run::SessionHandle::busy)
}

/// `/session/*`: the agent session host. Attach streams until the session ends or the client goes; the session stays either way.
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
    reply(&crate::session_run::answer(&handle, &call, &bytes))
}

/// `POST /refresh/silence`: the mention scan of a list of URLs. Its own task, like the PR list refresh.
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

async fn upstream_status(core: &Core) -> Option<serde_json::Value> {
    let up = core.upstream()?;
    let req = Request::builder()
        .method(Method::GET)
        .uri("/status")
        .header("host", "obd")
        .body(Empty::<Bytes>::new())
        .ok()?;
    let fetch = async {
        let resp = match forward(up.sock(), req).await {
            Ok(resp) => resp,
            Err(err) => {
                // streams and status calls may be all the traffic there is, so they bring a dead server back too
                if matches!(err, ProxyError::Unavailable(_)) {
                    up.start_if_due(Instant::now());
                }
                return None;
            }
        };
        if !resp.status().is_success() {
            return None;
        }
        let bytes = Limited::new(resp.into_body(), STATUS_BODY_MAX)
            .collect()
            .await
            .ok()?
            .to_bytes();
        serde_json::from_slice(&bytes).ok()
    };
    tokio::time::timeout(STATUS_UPSTREAM_WAIT, fetch)
        .await
        .ok()
        .flatten()
}

async fn publish(core: &Core, req: Request<Incoming>) -> Response<Body> {
    let Ok(bytes) = Limited::new(req.into_body(), PUBLISH_BODY_MAX)
        .collect()
        .await
        .map(http_body_util::Collected::to_bytes)
    else {
        return reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "bad body" }),
        ));
    };
    match serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| value.get("key")?.as_str().map(str::to_owned))
    {
        Some(key) => {
            core.events().publish(&key);
            reply(&Reply::json(200, &serde_json::json!({ "ok": true })))
        }
        None => reply(&Reply::json(
            400,
            &serde_json::json!({ "error": "expected a key string" }),
        )),
    }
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
                // nothing listens: bring the server back (throttled); this caller falls back to its own path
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
