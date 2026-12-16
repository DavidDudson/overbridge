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
mod tests {
    use super::*;
    use http_body_util::Full;
    use std::os::unix::fs::MetadataExt as _;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::UnixStream;

    /// A short path: a unix socket path must fit `sockaddr_un`, and the default temp dir may not.
    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("obd")
            .tempdir_in("/tmp")
            .unwrap()
    }

    fn cfg(root: &Path, pid: u32, version: &str, build_time: Option<f64>) -> Config {
        Config {
            worker_file: None,
            passes: Vec::new(),
            watch: None,
            root: root.to_path_buf(),
            stem: "obd".to_owned(),
            id: BuildId {
                version: version.to_owned(),
                build_time,
            },
            pid,
            uid: 1000,
            runtime_dir: root.to_path_buf(),
            upstream: None,
        }
    }

    fn start(cfg: &Config, alive: bool) -> Option<Daemon> {
        Daemon::start(cfg, move |_| alive, SystemTime::now()).unwrap()
    }

    async fn get(sock: &Path, extra: &str) -> (u16, String) {
        let mut text = UnixStream::connect(sock).await.unwrap();
        let req = format!("GET /status HTTP/1.1\r\nhost: x\r\nconnection: close\r\n{extra}\r\n");
        text.write_all(req.as_bytes()).await.unwrap();
        let mut raw = String::new();
        text.read_to_string(&mut raw).await.unwrap();
        let status = raw.split(' ').nth(1).unwrap().parse().unwrap();
        (
            status,
            raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned(),
        )
    }

    #[tokio::test]
    async fn a_daemon_whose_clients_have_all_gone_exits_when_idle() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", None);
        let entry = start(&item, true)
            .unwrap()
            .with_idle(Duration::from_millis(20), Duration::from_millis(500));
        let task = tokio::spawn(entry.run(std::future::pending()));

        let (status, _) = get(&item.sock(), "").await;
        assert_eq!(status, 200);
        let ended = tokio::time::timeout(Duration::from_secs(30), task).await;
        assert!(
            ended.is_ok(),
            "a finished connection no longer holds the daemon up"
        );
    }

    #[tokio::test]
    async fn a_running_session_keeps_an_idle_daemon_up_until_it_ends() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", None);
        let entry = start(&item, true)
            .unwrap()
            .with_idle(Duration::from_millis(10), Duration::from_millis(50));
        let handle = crate::session_run::SessionHandle::native();
        entry.core().set_sessions(handle.clone());
        let body = serde_json::json!({ "id": "w", "argv": ["cat"], "cwd": dir.path() }).to_string();
        let spawned = crate::session_run::answer(
            &handle,
            &crate::session_route::Call::Spawn,
            body.as_bytes(),
        );
        assert_eq!(spawned.status, 200);
        let mut task = tokio::spawn(entry.run(std::future::pending()));

        let early = tokio::time::timeout(Duration::from_millis(600), &mut task).await;
        assert!(early.is_err(), "a hosted session holds the daemon up");

        handle.stop_all();
        let ended = tokio::time::timeout(Duration::from_secs(30), task).await;
        assert!(ended.is_ok(), "the daemon idles out once no session runs");
    }

    #[tokio::test]
    async fn serves_status_on_a_0600_socket() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", None);
        let entry = start(&item, true).unwrap();
        let task = tokio::spawn(entry.run(std::future::pending()));

        let (status, body) = get(&item.sock(), "").await;
        assert_eq!(status, 200);
        assert!(
            body.contains(r#""pid":100"#) && body.contains(r#""version":"v1""#),
            "{body}"
        );
        assert_eq!(fs::metadata(item.sock()).unwrap().mode() & 0o777, 0o600);
        task.abort();
    }

    #[tokio::test]
    async fn a_second_start_with_a_live_holder_gets_none_and_leaves_the_files() {
        let dir = short_tmp();
        let first = start(&cfg(dir.path(), 100, "v1", None), true);
        assert!(first.is_some());
        assert!(start(&cfg(dir.path(), 200, "v1", None), true).is_none());
        assert_eq!(
            fs::read_to_string(cfg(dir.path(), 0, "v1", None).pid_file()).unwrap(),
            "100"
        );
    }

    #[tokio::test]
    async fn a_stale_socket_and_pid_file_from_a_crash_are_replaced() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 200, "v1", None);
        fs::create_dir_all(meta_dir(dir.path())).unwrap();
        fs::write(item.sock(), "").unwrap();
        fs::write(item.pid_file(), "999999999").unwrap();

        let entry = start(&item, false).unwrap();
        let task = tokio::spawn(entry.run(std::future::pending()));
        assert_eq!(get(&item.sock(), "").await.0, 200);
        assert_eq!(fs::read_to_string(item.pid_file()).unwrap(), "200");
        task.abort();
    }

    #[tokio::test]
    async fn only_a_client_of_a_newer_build_makes_it_exit_and_it_cleans_up() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", Some(1000.0));
        let entry = start(&item, true).unwrap();
        let core = entry.core();
        let task = tokio::spawn(entry.run(std::future::pending()));

        for extra in [
            "x-overbridge-version: v2\r\nx-overbridge-build: 999\r\n",
            "x-overbridge-version: v2\r\nx-overbridge-build: 1000\r\n",
            "x-overbridge-version: v2\r\n",
        ] {
            assert_eq!(get(&item.sock(), extra).await.0, 409, "{extra}");
        }
        assert!(!core.draining() && !task.is_finished());

        assert_eq!(
            get(
                &item.sock(),
                "x-overbridge-version: v2\r\nx-overbridge-build: 1001\r\n"
            )
            .await
            .0,
            409
        );
        task.await.unwrap();
        assert_eq!(
            (item.sock().exists(), item.pid_file().exists()),
            (false, false)
        );
    }

    #[tokio::test]
    async fn a_stop_signal_ends_the_run_and_releases_the_files() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", None);
        let entry = start(&item, true).unwrap();
        entry.run(std::future::ready(())).await;
        assert_eq!(
            (item.sock().exists(), item.pid_file().exists()),
            (false, false)
        );
    }

    #[tokio::test]
    async fn an_owning_daemon_samples_usage_and_withdraws_its_marker_on_exit() {
        let dir = short_tmp();
        let mut item = cfg(dir.path(), std::process::id(), "v1", None);
        item.passes = vec![crate::pass::PassName::Usage];
        let meta = meta_dir(dir.path());
        let entry = start(&item, true).unwrap();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let run = tokio::spawn(entry.run(async move {
            drop(stopped.await);
        }));

        let usage = crate::usage_pass::usage_path(&meta);
        let mut waited = 0;
        while !usage.exists() && waited < 500 {
            tokio::time::sleep(Duration::from_millis(20)).await;
            waited += 1;
        }
        let marker = fs::read_to_string(crate::pass::marker_path(&meta)).unwrap();
        stop.send(()).unwrap();
        run.await.unwrap();

        assert!(usage.exists(), "the first tick samples usage");
        let marker: crate::pass::Marker = serde_json::from_str(&marker).unwrap();
        assert_eq!(
            (marker.pid, marker.passes, marker.at > 0),
            (std::process::id(), vec![crate::pass::PassName::Usage], true)
        );
        assert!(!crate::pass::marker_path(&meta).exists());
    }

    #[tokio::test]
    async fn a_daemon_that_owns_no_pass_writes_no_marker() {
        let dir = short_tmp();
        let item = cfg(dir.path(), 100, "v1", None);
        let entry = start(&item, true).unwrap();
        entry.run(std::future::ready(())).await;
        assert!(!crate::pass::marker_path(&meta_dir(dir.path())).exists());
    }

    #[test]
    fn config_reads_the_ts_servers_environment() {
        let env = |key: &str| match key {
            "OVERBRIDGE_ROOT" => Some("/nonexistent/root".to_owned()),
            "OVERBRIDGE_VERSION" => Some("v1.2.3".to_owned()),
            "OVERBRIDGE_BUILD_TIME" => Some("1763200000".to_owned()),
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".to_owned()),
            _ => None,
        };
        let item = Config::from_env(env, "obd", 7, 1000, Path::new("/tmp"));
        assert_eq!(
            (
                item.root.as_path(),
                item.id.version.as_str(),
                item.id.build_time,
                item.runtime_dir.as_path()
            ),
            (
                Path::new("/nonexistent/root"),
                "v1.2.3",
                Some(1_763_200_000.0),
                Path::new("/run/user/1000")
            )
        );
    }

    /// A stand-in TS server: answers `/status` with counters and echoes every other request's method, path and version header.
    fn fake_upstream(sock: &Path) -> tokio::task::JoinHandle<()> {
        let listener = UnixListener::bind(sock).unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let svc = service_fn(|req: Request<Incoming>| async move {
                        let body = if req.uri().path() == "/status" {
                            r#"{"version":"v0","pid":7,"hits":3}"#.to_owned()
                        } else {
                            let value = req
                                .headers()
                                .get("x-overbridge-version")
                                .and_then(|value| value.to_str().ok())
                                .unwrap_or("-");
                            format!(
                                r#"{{"echo":"{} {}","v":"{value}"}}"#,
                                req.method(),
                                req.uri().path_and_query().map_or("", |item| item.as_str())
                            )
                        };
                        Ok::<_, std::convert::Infallible>(Response::new(Full::new(Bytes::from(
                            body,
                        ))))
                    });
                    let _served = http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), svc)
                        .await
                        .is_ok();
                });
            }
        })
    }

    fn front_cfg(root: &Path, pid: u32) -> Config {
        Config {
            worker_file: None,
            passes: Vec::new(),
            watch: None,
            upstream: Some(UpstreamConfig {
                stem: "server-ts".to_owned(),
                start: vec![],
            }),
            ..cfg(root, pid, "v1", None)
        }
    }

    async fn call(sock: &Path, method: &str, path: &str, extra: &str, body: &str) -> (u16, String) {
        let mut text = UnixStream::connect(sock).await.unwrap();
        let req = format!(
            "{method} {path} HTTP/1.1\r\nhost: x\r\nconnection: close\r\ncontent-length: {}\r\n{extra}\r\n{body}",
            body.len()
        );
        text.write_all(req.as_bytes()).await.unwrap();
        let mut raw = String::new();
        text.read_to_string(&mut raw).await.unwrap();
        let status = raw.split(' ').nth(1).unwrap().parse().unwrap();
        (
            status,
            raw.split("\r\n\r\n").nth(1).unwrap_or_default().to_owned(),
        )
    }

    #[tokio::test]
    async fn every_other_route_is_proxied_unchanged_to_the_upstream() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let up = item.upstream.as_ref().unwrap();
        let up_sock = socket_path(&item.root, &up.stem, item.uid, &item.runtime_dir);
        fs::create_dir_all(meta_dir(dir.path())).unwrap();
        let fake = fake_upstream(&up_sock);
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

        let (status, body) = call(
            &item.sock(),
            "POST",
            "/refresh/top/w1?async=1",
            "x-overbridge-version: v1\r\n",
            "",
        )
        .await;
        assert_eq!(
            (status, body.as_str()),
            (200, r#"{"echo":"POST /refresh/top/w1?async=1","v":"v1"}"#)
        );
        task.abort();
        fake.abort();
    }

    #[tokio::test]
    async fn status_is_the_upstreams_counters_under_the_daemons_identity() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let up_sock = socket_path(&item.root, "server-ts", item.uid, &item.runtime_dir);
        fs::create_dir_all(meta_dir(dir.path())).unwrap();
        let fake = fake_upstream(&up_sock);
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

        let (status, body) = call(&item.sock(), "GET", "/status", "", "").await;
        let value: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (
                status,
                value["hits"].clone(),
                value["pid"].clone(),
                value["version"].clone()
            ),
            (200, 3.into(), 100.into(), "v1".into())
        );
        task.abort();
        fake.abort();
    }

    #[tokio::test]
    async fn a_down_upstream_is_a_502_and_status_still_answers() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

        let (status, body) = call(&item.sock(), "POST", "/refresh/top/w1", "", "").await;
        assert_eq!(status, 502);
        assert!(body.contains("upstream unavailable"), "{body}");
        let (status, body) = call(&item.sock(), "GET", "/status", "", "").await;
        assert!(status == 200 && body.contains(r#""pid":100"#), "{body}");
        task.abort();
    }

    #[tokio::test]
    async fn a_status_call_with_the_upstream_down_starts_it() {
        let dir = short_tmp();
        let marker = dir.path().join("started");
        let item = Config {
            upstream: Some(UpstreamConfig {
                stem: "server-ts".to_owned(),
                start: vec!["touch".to_owned(), marker.to_string_lossy().into_owned()],
            }),
            ..cfg(dir.path(), 100, "v1", None)
        };
        let entry = start(&item, true).unwrap();
        let core = entry.core();
        let task = tokio::spawn(entry.run(std::future::pending()));

        let (status, _) = call(&item.sock(), "GET", "/status", "", "").await;
        assert_eq!(status, 200);
        assert!(core.upstream().is_some(), "fronted");
        let seen = tokio::time::timeout(Duration::from_secs(10), async {
            while !marker.exists() {
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(seen.is_ok(), "the start command ran");
        task.abort();
    }

    #[tokio::test]
    async fn a_client_of_another_build_is_refused_before_the_upstream_sees_it() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        // no upstream listening: a proxied request would be a 502, so a 409 proves the gate answered
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));
        let (status, _) = call(
            &item.sock(),
            "POST",
            "/refresh/top/w1",
            "x-overbridge-version: v2\r\n",
            "",
        )
        .await;
        assert_eq!(status, 409);
        task.abort();
    }

    #[tokio::test]
    async fn events_stream_a_published_key_to_subscribers() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));

        let mut sub = UnixStream::connect(item.sock()).await.unwrap();
        sub.write_all(b"GET /events HTTP/1.1\r\nhost: x\r\naccept: text/event-stream\r\n\r\n")
            .await
            .unwrap();
        let mut seen = String::new();
        let mut buf = [0_u8; 512];
        while !seen.contains(": connected") {
            let count = sub.read(&mut buf).await.unwrap();
            seen.push_str(&String::from_utf8_lossy(buf.get(..count).unwrap()));
        }
        assert!(
            seen.starts_with("HTTP/1.1 200") && seen.contains("text/event-stream"),
            "{seen}"
        );

        let (status, _) = call(
            &item.sock(),
            "POST",
            "/events/publish",
            "content-type: application/json\r\n",
            r#"{"key":"top:w1"}"#,
        )
        .await;
        assert_eq!(status, 200);
        while !seen.contains("event: changed") {
            let count = sub.read(&mut buf).await.unwrap();
            seen.push_str(&String::from_utf8_lossy(buf.get(..count).unwrap()));
        }
        assert!(seen.contains(r#"data: {"key":"top:w1"}"#), "{seen}");

        let (_, status_body) = call(&item.sock(), "GET", "/status", "", "").await;
        assert!(status_body.contains(r#""subscribers":1"#), "{status_body}");
        task.abort();
    }

    #[tokio::test]
    async fn a_bad_publish_body_is_a_400() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let task = tokio::spawn(start(&item, true).unwrap().run(std::future::pending()));
        for body in ["", "nope", r#"{"key":5}"#, "{}"] {
            assert_eq!(
                call(&item.sock(), "POST", "/events/publish", "", body)
                    .await
                    .0,
                400,
                "{body:?}"
            );
        }
        task.abort();
    }

    #[tokio::test]
    async fn exit_ends_event_streams_and_asks_the_upstream_to_go() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let mut child = tokio::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        fs::create_dir_all(meta_dir(dir.path())).unwrap();
        fs::write(
            meta_dir(dir.path()).join("server-ts.pid"),
            child.id().unwrap().to_string(),
        )
        .unwrap();
        let entry = start(&item, true).unwrap();
        let core = entry.core();
        let stream = core.events().subscribe(HEARTBEAT);
        entry.run(std::future::ready(())).await;

        assert_eq!(core.events().count(), 0);
        drop(stream);
        let status = child.wait().await.unwrap();
        assert!(
            !status.success(),
            "sleep was terminated, not finished: {status:?}"
        );
    }

    #[tokio::test]
    async fn a_daemon_that_lost_its_pid_file_leaves_the_upstream_to_its_successor() {
        let dir = short_tmp();
        let item = front_cfg(dir.path(), 100);
        let mut child = tokio::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        fs::create_dir_all(meta_dir(dir.path())).unwrap();
        fs::write(
            meta_dir(dir.path()).join("server-ts.pid"),
            child.id().unwrap().to_string(),
        )
        .unwrap();
        let entry = start(&item, true).unwrap();
        fs::write(item.pid_file(), "777").unwrap();
        entry.run(std::future::ready(())).await;

        assert!(
            child.try_wait().unwrap().is_none(),
            "the upstream still runs"
        );
        child.kill().await.unwrap();
    }

    #[rstest::rstest]
    #[case(false, Hold::Held, None)]
    #[case(true, Hold::Held, Some("daemon code was removed by an upgrade"))]
    #[case(true, Hold::PidTaken, Some("daemon code was removed by an upgrade"))]
    #[case(false, Hold::PidTaken, Some("lost the pid file to another start"))]
    #[case(false, Hold::SocketReplaced, Some("lost the socket to another start"))]
    fn the_sweep_tick_ends_the_daemon_for_gone_code_or_a_lost_hold(
        #[case] gone: bool,
        #[case] hold: Hold,
        #[case] want: Option<&str>,
    ) {
        assert_eq!(sweep_exit(gone, hold), want);
    }

    #[tokio::test(start_paused = true)]
    async fn a_removed_worker_file_ends_the_run_on_the_next_sweep_and_releases_the_files() {
        let tmp = short_tmp();
        let worker = tmp.path().join("obd-bin");
        fs::write(&worker, b"x").unwrap();
        let mut item = cfg(tmp.path(), 4242, "v1", None);
        item.worker_file = Some(worker.clone());
        let entry = start(&item, true).unwrap();
        let task = tokio::spawn(entry.run(std::future::pending()));
        tokio::time::sleep(SWEEP_TICK * 2).await;
        assert!(!task.is_finished());

        fs::remove_file(&worker).unwrap();
        tokio::time::sleep(SWEEP_TICK * 2).await;
        task.await.unwrap();
        assert!(!item.sock().exists() && !item.pid_file().exists());
    }

    #[tokio::test(start_paused = true)]
    async fn another_start_taking_the_pid_file_ends_the_run_after_two_readings_and_leaves_its_file()
    {
        let tmp = short_tmp();
        let item = cfg(tmp.path(), 4242, "v1", None);
        let entry = start(&item, true).unwrap();
        let task = tokio::spawn(entry.run(std::future::pending()));
        tokio::time::sleep(SWEEP_TICK * 2 + Duration::from_secs(1)).await;
        assert!(!task.is_finished());

        fs::write(item.pid_file(), "777").unwrap();
        tokio::time::sleep(SWEEP_TICK).await;
        assert!(!task.is_finished(), "one reading proves nothing");
        tokio::time::sleep(SWEEP_TICK).await;
        task.await.unwrap();
        assert_eq!(fs::read_to_string(item.pid_file()).unwrap(), "777");
        assert!(!item.sock().exists());
    }
}
