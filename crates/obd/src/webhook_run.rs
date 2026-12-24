//! The receiver itself: a loopback listener over the pure core in [`crate::webhook`].
//!
//! Port of `src/webhook-run.ts`. obd starts it
//! only when it fronts the TS server (which then does not bind the port), and it never takes the
//! daemon down: a port it cannot bind is logged and the receiver stays off.

use std::collections::HashSet;
use std::convert::Infallible;
use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Number, Value};
use tokio::net::TcpListener;
use tokio::task::{JoinHandle, JoinSet};

use crate::webhook::{self, Decide, DeliveryRing, Reply, WakeBatcher, decide, precheck};

/// How long a secret read by command is kept before the command runs again.
pub(crate) const SECRET_TTL_MS: i64 = 5 * 60_000;
/// The longest the secret command may run.
pub(crate) const SECRET_COMMAND_MS: u64 = 10_000;
/// How long a failed secret command is not run again, so unauthenticated requests cannot spawn it over and over.
pub(crate) const SECRET_RETRY_MS: i64 = 30_000;
/// How long a peer may take to send its request line and headers, and then its body, before the connection is dropped.
pub const READ_LIMIT: Duration = Duration::from_secs(10);
/// Connections served at once; further ones wait in the kernel's backlog.
pub const MAX_CONNECTIONS: usize = 64;
/// Tries at binding a port an older daemon still holds while it drains, and the wait between them.
pub const BIND_ATTEMPTS: u32 = 20;
pub const BIND_WAIT: Duration = Duration::from_millis(500);
/// Pause after a failed `accept` (out of file descriptors, say), so it cannot spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(100);

/// `<meta>/webhook-deliveries.json`.
#[must_use]
pub fn deliveries_path(meta: &Path) -> PathBuf {
    meta.join("webhook-deliveries.json")
}

pub use ob_prlist::hints_path;

/// Milliseconds since the epoch, as `Date.now()`.
#[must_use]
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|data| i64::try_from(data.as_millis()).ok())
        .unwrap_or(0)
}

/// `watch.webhooks` from the resolved root layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebhookConfig {
    pub port: u16,
    pub secret_env: String,
    pub secret_command: Vec<String>,
    pub max_body_kb: usize,
    pub events: HashSet<String>,
}

impl WebhookConfig {
    /// The receiver's settings when it is to run: `watch.enabled` and `watch.webhooks.enabled` (webhooks follow the watch).
    #[must_use]
    pub fn from_layers(layers: &Value) -> Option<Self> {
        let watch = layers.get("watch")?;
        let hooks = watch.get("webhooks")?;
        if watch.get("enabled")? != &Value::Bool(true)
            || hooks.get("enabled")? != &Value::Bool(true)
        {
            return None;
        }
        let strings = |key: &str| -> Vec<String> { string_list(hooks.get(key)) };
        Some(Self {
            port: u16::try_from(hooks.get("port")?.as_u64()?).ok()?,
            secret_env: hooks.get("secretEnv")?.as_str()?.to_owned(),
            secret_command: strings("secretCommand"),
            max_body_kb: usize::try_from(hooks.get("maxBodyKb")?.as_u64()?).ok()?,
            events: strings("events").into_iter().collect(),
        })
    }
}

/// `github-orgs`.
#[must_use]
pub fn github_orgs(layers: &Value) -> Vec<String> {
    string_list(layers.get("githubOrgs"))
}

fn string_list(val: Option<&Value>) -> Vec<String> {
    val.and_then(Value::as_array).map_or_default(|label| {
        label
            .iter()
            .filter_map(|val| val.as_str().map(str::to_owned))
            .collect()
    })
}

/// Whether a delivery for `repo` concerns anything watched: a repo with a listed PR, or an owner named in `github-orgs`.
#[must_use]
pub fn is_relevant<State: std::hash::BuildHasher>(
    repo: &str,
    listed: &HashSet<String, State>,
    orgs: &[String],
) -> bool {
    let slug = repo.to_lowercase();
    listed.contains(&slug)
        || orgs
            .iter()
            .any(|opts| slug.starts_with(&format!("{}/", opts.to_lowercase())))
}

/// The repos of the cached `@prs` list, lower-cased (`<meta>/prlist-prs.json`, written by either server).
#[must_use]
pub fn listed_repos(meta: &Path) -> HashSet<String> {
    let rows = std::fs::read_to_string(meta.join("prlist-prs.json"))
        .ok()
        .and_then(|ticket| serde_json::from_str::<Value>(&ticket).ok());
    rows.as_ref()
        .and_then(|val| val.get("rows"))
        .and_then(Value::as_array)
        .map_or_default(|rows| {
            rows.iter()
                .filter_map(|result| {
                    result
                        .get("repo")
                        .and_then(Value::as_str)
                        .map(str::to_lowercase)
                })
                .collect()
        })
}

fn load_ring(meta: &Path) -> DeliveryRing {
    std::fs::read_to_string(deliveries_path(meta))
        .ok()
        .and_then(|ticket| serde_json::from_str::<Value>(&ticket).ok())
        .map_or_default(|val| DeliveryRing::from_json(&val))
}

fn save_ring(meta: &Path, ring: &mut DeliveryRing, now: i64) -> std::io::Result<()> {
    std::fs::create_dir_all(meta)?;
    let path = deliveries_path(meta);
    let text = format!("{}\n", ring.to_json(now));
    ob_fs::write_atomic_mode(&path, text.as_bytes(), 0o600).map_err(Into::into)
}

/// Append one hint to `<meta>/watch-hints.jsonl` (0600), as one write so a reader never sees half a line.
///
/// # Errors
/// The I/O failure.
pub fn append_hint(meta: &Path, hint: &webhook::Hint) -> std::io::Result<()> {
    std::fs::create_dir_all(meta)?;
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(hints_path(meta))?;
    file.write_all(format!("{}\n", hint.line()).as_bytes())
}

/// What a relevant hint does beyond the file: drop the TS server's cached reads, expire its PR list, wake the watch.
pub trait Effects: Send + Sync + 'static {
    /// Drop gh-bulk and PR-context entries for these PRs (none: the repo's).
    fn invalidate(&self, repo: &str, numbers: &[Number]);
    /// Make the cached `@prs` list count as old, so the next refresh reads.
    fn expire_list(&self);
    /// Ask the sidebars for a watch tick now.
    fn wake(&self);
}

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;
type Env = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// Run a secret command and give its first output line; none when it fails or times out.
pub type CommandRunner = Arc<
    dyn Fn(Vec<String>) -> std::pin::Pin<Box<dyn Future<Output = Option<String>> + Send>>
        + Send
        + Sync,
>;

/// Run `argv` with no stdin for at most `SECRET_COMMAND_MS`; its first stdout line when it exits 0.
pub async fn run_command(argv: Vec<String>) -> Option<String> {
    let (program, rest) = argv.split_first()?;
    let child = tokio::process::Command::new(program)
        .args(rest)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .ok()?;
    let out = tokio::time::timeout(
        Duration::from_millis(SECRET_COMMAND_MS),
        child.wait_with_output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status.success().then_some(())?;
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .lines()
        .next()
        .map(str::to_owned)
}

#[derive(Debug, Default)]
struct Held {
    value: Option<(String, i64)>,
    failed_at: Option<i64>,
}

/// The secret: the named variable, else the command's first output line (kept `SECRET_TTL_MS`). None when neither gives one.
pub struct SecretSource {
    env_name: String,
    command: Vec<String>,
    env: Env,
    now: Clock,
    runner: CommandRunner,
    // held across the command, so concurrent requests share one run
    held: tokio::sync::Mutex<Held>,
}

impl std::fmt::Debug for SecretSource {
    fn fmt(&self, func: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        func.debug_struct("SecretSource")
            .field("env_name", &self.env_name)
            .finish_non_exhaustive()
    }
}

impl SecretSource {
    pub fn new(
        env_name: String,
        command: Vec<String>,
        env: Env,
        now: Clock,
        runner: CommandRunner,
    ) -> Self {
        Self {
            env_name,
            command,
            env,
            now,
            runner,
            held: tokio::sync::Mutex::new(Held::default()),
        }
    }

    pub async fn get(&self) -> Option<String> {
        if let Some(val) = (self.env)(&self.env_name).filter(|val| !val.is_empty()) {
            return Some(val);
        }
        let mut held = self.held.lock().await;
        let now = (self.now)();
        if let Some((val, at)) = &held.value
            && now.saturating_sub(*at) < SECRET_TTL_MS
        {
            return Some(val.clone());
        }
        if self.command.is_empty()
            || held
                .failed_at
                .is_some_and(|func| now.saturating_sub(func) < SECRET_RETRY_MS)
        {
            return None;
        }
        let got = (self.runner)(self.command.clone()).await;
        let at = (self.now)();
        held.failed_at = got.is_none().then_some(at);
        if let Some(val) = &got {
            held.value = Some((val.clone(), at));
        }
        got
    }
}

/// Everything the receiver needs from outside.
#[derive(Clone)]
pub struct Wiring {
    pub meta: PathBuf,
    pub orgs: Vec<String>,
    pub effects: Arc<dyn Effects>,
    pub env: Env,
    pub now: Clock,
    pub runner: CommandRunner,
    /// Bind this port instead of the configured one (tests use 0).
    pub port: Option<u16>,
    /// Wait this long for a wake instead of what the batcher says (tests shorten it).
    pub wake_wait: Option<Duration>,
    /// How many times to try the bind while the port is in use.
    pub bind_attempts: u32,
    /// How long a peer may take over the headers and over the body.
    pub read_limit: Duration,
}

impl std::fmt::Debug for Wiring {
    fn fmt(&self, func: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        func.debug_struct("Wiring")
            .field("meta", &self.meta)
            .finish_non_exhaustive()
    }
}

impl Wiring {
    /// The process environment, the system clock and the real secret command.
    #[must_use]
    pub fn live(meta: PathBuf, orgs: Vec<String>, effects: Arc<dyn Effects>) -> Self {
        Self {
            meta,
            orgs,
            effects,
            env: Arc::new(|key_k| std::env::var(key_k).ok()),
            now: Arc::new(now_ms),
            runner: Arc::new(|argv| Box::pin(run_command(argv))),
            port: None,
            wake_wait: None,
            bind_attempts: BIND_ATTEMPTS,
            read_limit: READ_LIMIT,
        }
    }
}

struct Shared {
    cfg: WebhookConfig,
    wiring: Wiring,
    secret: SecretSource,
    ring: Mutex<DeliveryRing>,
    batcher: Mutex<WakeBatcher>,
    wake_timer: Mutex<Option<JoinHandle<()>>>,
    dropped_logged: Mutex<HashSet<String>>,
}

fn locked<Item>(msg: &Mutex<Item>) -> MutexGuard<'_, Item> {
    msg.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Shared {
    fn hint(self: &Arc<Self>, handle: &webhook::Hint) -> Result<(), ()> {
        let ws = &self.wiring;
        if !is_relevant(&handle.repo, &listed_repos(&ws.meta), &ws.orgs) {
            // once per repo, so a repo missing from the cached @prs list is diagnosable
            if locked(&self.dropped_logged).insert(handle.repo.clone()) {
                tracing::info!(
                    "webhooks: ignoring {} for {}: no listed PR and not under github-orgs",
                    handle.event,
                    handle.repo
                );
            }
            return Ok(());
        }
        // the hint first: a refresh that runs between the two steps then still reads in full
        append_hint(&ws.meta, handle)
            .map_err(|err| tracing::warn!(error = %err, "webhooks: could not write the hint"))?;
        ws.effects.invalidate(&handle.repo, &handle.numbers);
        ws.effects.expire_list();
        self.poke();
        Ok(())
    }

    fn poke(self: &Arc<Self>) {
        let Some(wait) = locked(&self.batcher).poke((self.wiring.now)()) else {
            return;
        };
        let me = Arc::clone(self);
        let timer = tokio::spawn(async move {
            let wait = me
                .wiring
                .wake_wait
                .unwrap_or_else(|| Duration::from_millis(u64::try_from(wait).unwrap_or(0)));
            tokio::time::sleep(wait).await;
            locked(&me.batcher).fired((me.wiring.now)());
            me.wiring.effects.wake();
        });
        *locked(&self.wake_timer) = Some(timer);
    }

    async fn serve(self: Arc<Self>, req: Request<Incoming>) -> Response<Full<Bytes>> {
        let (parts, body) = req.into_parts();
        let method = parts.method.as_str();
        let path = parts.uri.path();
        let max = self.cfg.max_body_kb.saturating_mul(1024);
        if let Some(result) = precheck(method, path, 0, max) {
            return answer(&result);
        }
        let read = tokio::time::timeout(
            self.wiring.read_limit,
            Limited::new(body, max.saturating_add(1)).collect(),
        )
        .await;
        let body = match read {
            Err(_elapsed) => return text(408, "request timeout"),
            Ok(Ok(second)) => second.to_bytes(),
            Ok(Err(err))
                if err
                    .downcast_ref::<http_body_util::LengthLimitError>()
                    .is_some() =>
            {
                return answer(&Reply {
                    status: 413,
                    body: "body too large",
                });
            }
            Ok(Err(_)) => return text(400, "unreadable body"),
        };
        if let Some(result) = precheck(method, path, body.len(), max) {
            return answer(&result);
        }
        let secret = self.secret.get().await;
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|val| val.to_str().ok())
                .map(str::to_owned)
        };
        let now = (self.wiring.now)();
        let meta = self.wiring.meta.clone();
        let mut on_hint = |handle: &webhook::Hint| self.hint(handle);
        let mut persist = |ring: &mut DeliveryRing| {
            // the ring then lives in memory only
            let _kept = save_ring(&meta, ring, now).is_ok();
        };
        let mut ring = locked(&self.ring);
        let mut data = Decide {
            ring: &mut ring,
            now,
            events: &self.cfg.events,
            on_hint: &mut on_hint,
            persist: Some(&mut persist),
        };
        let decided = decide(secret.as_deref(), &body, &header, &mut data);
        drop(ring);
        answer(&decided)
    }
}

fn text(status: u16, body: &'static str) -> Response<Full<Bytes>> {
    let mut result = Response::new(Full::new(Bytes::from_static(body.as_bytes())));
    *result.status_mut() = hyper::StatusCode::from_u16(status).unwrap_or(hyper::StatusCode::OK);
    result
}

fn answer(result: &Reply) -> Response<Full<Bytes>> {
    text(result.status, result.body)
}

/// Effects on the TS server obd fronts, as requests to its socket: `POST /gh/invalidate`, `/watch/expire` and `/watch/wake`.
///
/// Each is sent on its own task with a short limit; one that fails is only logged, since the hint file still carries the news.
#[derive(Debug, Clone)]
pub struct UpstreamEffects {
    pub sock: PathBuf,
}

/// How long one request to the TS server may take.
pub const EFFECT_LIMIT: Duration = Duration::from_millis(500);

impl UpstreamEffects {
    fn send(&self, target: String) {
        let sock = self.sock.clone();
        tokio::spawn(async move {
            match crate::upstream::post(&sock, &target, EFFECT_LIMIT).await {
                Ok(status) if status < 300 => {}
                Ok(status) => tracing::debug!(status, target, "webhooks: the TS server refused"),
                Err(err) => {
                    tracing::debug!(error = %err, target, "webhooks: the TS server did not answer");
                }
            }
        });
    }
}

impl Effects for UpstreamEffects {
    fn invalidate(&self, repo: &str, numbers: &[Number]) {
        // the route takes owner/name only, so anything else would be a 400
        let part = |pred: &str| {
            !pred.is_empty()
                && pred.bytes().all(|second| {
                    second.is_ascii_alphanumeric() || matches!(second, b'_' | b'.' | b'-')
                })
        };
        let ok = repo
            .split_once('/')
            .is_some_and(|(owner, name)| part(owner) && part(name));
        if !ok {
            return;
        }
        let nums: Vec<String> = numbers
            .iter()
            .filter_map(Number::as_i64)
            .filter(|count| *count > 0)
            .map(|count| count.to_string())
            .collect();
        self.send(format!(
            "/gh/invalidate?repo={repo}&numbers={}",
            nums.join(",")
        ));
    }

    fn expire_list(&self) {
        self.send("/watch/expire".to_owned());
    }

    fn wake(&self) {
        self.send("/watch/wake".to_owned());
    }
}

/// Start the receiver the daemon's config asks for.
///
/// It starts when obd fronts the TS server, `watch` and
/// `watch.webhooks` are enabled. None when any is not (the TS server then keeps the receiver), or the port cannot be bound.
pub async fn start_for(cfg: &crate::daemon::Config) -> Option<Receiver> {
    let upstream = cfg.upstream.as_ref()?;
    let file = cfg.root.join(ob_config::ROOT_CONFIG_FILE);
    let layers = match ob_config::load_root_layers(&file) {
        Ok(label) => label,
        Err(err) => {
            tracing::warn!(
                "webhooks: not started, {} is not readable: {err}",
                file.display()
            );
            return None;
        }
    };
    let json = layers.to_json();
    let Some(wh) = WebhookConfig::from_layers(json) else {
        if json.pointer("/watch/enabled") == Some(&Value::Bool(true))
            && json.pointer("/watch/webhooks/enabled") == Some(&Value::Bool(true))
        {
            tracing::warn!(
                "webhooks: not started. watch.webhooks has a missing or mistyped port, secret-env, max-body-kb or events. Fix the config: the TS server leaves its receiver to obd"
            );
        }
        return None;
    };
    let sock = crate::files::socket_path(&cfg.root, &upstream.stem, cfg.uid, &cfg.runtime_dir);
    let effects = Arc::new(UpstreamEffects { sock });
    Receiver::start(
        wh,
        Wiring::live(
            crate::files::meta_dir(&cfg.root),
            github_orgs(json),
            effects,
        ),
    )
    .await
}

/// Bind 127.0.0.1:`port`, trying again while it is in use: an old daemon that is draining still holds it for a moment, and
/// the TS server has left it to obd. None, logged, when every try fails.
async fn bind_with_retry(port: u16, attempts: u32) -> Option<TcpListener> {
    let mut left = attempts.max(1);
    loop {
        left = left.saturating_sub(1);
        match TcpListener::bind(("127.0.0.1", port)).await {
            Ok(label) => return Some(label),
            Err(err) if err.kind() == std::io::ErrorKind::AddrInUse && left > 0 => {
                tokio::time::sleep(BIND_WAIT).await;
            }
            Err(err) => {
                tracing::warn!(
                    "webhooks: could not listen on 127.0.0.1:{port}: {err}; deliveries are refused until obd restarts"
                );
                return None;
            }
        }
    }
}

/// A running receiver.
pub struct Receiver {
    port: u16,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
}

impl std::fmt::Debug for Receiver {
    fn fmt(&self, func: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        func.debug_struct("Receiver")
            .field("port", &self.port)
            .finish_non_exhaustive()
    }
}

impl Receiver {
    /// Bind 127.0.0.1 and serve. None when the port cannot be bound: that is logged, and the daemon carries on.
    pub async fn start(cfg: WebhookConfig, wiring: Wiring) -> Option<Self> {
        let want = wiring.port.unwrap_or(cfg.port);
        if (wiring.env)(&cfg.secret_env).is_none_or(|val| val.is_empty())
            && cfg.secret_command.is_empty()
        {
            tracing::warn!(
                "webhooks: no secret, so every delivery gets 503. Set {} in the daemon's environment or watch.webhooks.secret-command",
                cfg.secret_env
            );
        }
        let listener = bind_with_retry(want, wiring.bind_attempts).await?;
        let port = listener.local_addr().ok()?.port();
        tracing::info!("webhooks: listening on 127.0.0.1:{port}");
        let shared = Arc::new(Shared {
            secret: SecretSource::new(
                cfg.secret_env.clone(),
                cfg.secret_command.clone(),
                Arc::clone(&wiring.env),
                Arc::clone(&wiring.now),
                Arc::clone(&wiring.runner),
            ),
            ring: Mutex::new(load_ring(&wiring.meta)),
            batcher: Mutex::new(WakeBatcher::default()),
            wake_timer: Mutex::new(None),
            dropped_logged: Mutex::new(HashSet::new()),
            cfg,
            wiring,
        });
        let serving = Arc::clone(&shared);
        let accept = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept(), if conns.len() < MAX_CONNECTIONS => {
                        let (stream, _) = match accepted {
                            Ok(arg) => arg,
                            Err(err) => {
                                tracing::warn!(error = %err, "webhooks: accept failed");
                                tokio::time::sleep(ACCEPT_BACKOFF).await;
                                continue;
                            }
                        };
                        let read_limit = serving.wiring.read_limit;
                        let shared = Arc::clone(&serving);
                        conns.spawn(async move {
                            let svc = service_fn(move |req| {
                                let shared = Arc::clone(&shared);
                                async move { Ok::<_, Infallible>(shared.serve(req).await) }
                            });
                            let _ended = hyper::server::conn::http1::Builder::new()
                                .timer(TokioTimer::new())
                                .header_read_timeout(read_limit)
                                .serve_connection(TokioIo::new(stream), svc)
                                .await;
                        });
                    }
                    Some(_done) = conns.join_next(), if !conns.is_empty() => {}
                }
            }
        });
        Some(Self {
            port,
            shared,
            accept,
        })
    }

    /// The port it listens on.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Stop listening and cancel a wake still waiting, so none fires after shutdown.
    pub fn stop(self) {
        self.accept.abort();
        let timer = locked(&self.shared.wake_timer).take();
        if let Some(timer) = timer {
            timer.abort();
        }
        locked(&self.shared.batcher).dispose();
    }
}
