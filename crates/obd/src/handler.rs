//! What the daemon answers, with no socket in sight: the version gate, and which route a request takes.

use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use hyper::Method;
use hyper::header::HeaderMap;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::action_run::ActionHandle;
use crate::batch_run::{BatchHandle, ROUTE as PR_CHECKS};
use crate::ci_run::{CiHandle, ROUTE as CI_LOGS};
use crate::context_run::{ContextHandle, ROUTE as PR_CONTEXT};
use crate::diff_run::{DiffHandle, diff_of};
use crate::events::Events;
use crate::gh_run::{GhHandle, INVALIDATE as GH_INVALIDATE, READ as GH_READ};
use crate::keep_run::KeepHandle;
use crate::local_run::local_of;
use crate::lsp_route;
use crate::lsp_run::LspHandle;
use crate::perf_run::{PerfHandle, ROUTE as PERF};
use crate::prlist_run::{PrListHandle, is_route};
use crate::session_route::{self, Call};
use crate::session_run::SessionHandle;
use crate::silence_run::{ROUTE as SILENCE_ROUTE, SilenceHandle};
use crate::sweep_run::{ROUTE as SWEEP, SweepHandle};
use crate::top_run::{ROUTE_PREFIX as TOP_PREFIX, TopHandle};
use crate::upstream::Upstream;
use crate::version::{BuildId, PROTOCOL, parse_build_time, should_replace};
use crate::view_run::{ViewHandle, view_of};
use crate::watch_route::{EXPIRE as WATCH_EXPIRE, WAKE as WATCH_WAKE, WakeHandle};
use crate::worklist_run::{ROUTE as WORKLIST, WorklistHandle};

/// `GET /v1/hello`: the handshake route.
pub const HELLO: &str = "/v1/hello";
pub const VERSION_HEADER: &str = "x-overbridge-version";
/// The caller's build time (seconds since epoch), sent only when it has one.
pub const BUILD_HEADER: &str = "x-overbridge-build";

/// A daemon with no request for this long, and nothing open, exits.
pub const IDLE_EXIT: Duration = Duration::from_mins(10);

/// What every request reads: who this daemon is, and whether it is on its way out.
#[derive(Debug)]
pub struct Core {
    id: BuildId,
    pid: u32,
    events: Events,
    /// The TS server behind this daemon; none means obd answers alone (the sidecar).
    upstream: Option<Upstream>,
    /// The PR list refresh; the TS server answers when obd has no service.
    prlist: OnceLock<PrListHandle>,
    /// The mention scan, once obd can answer it (it shares the PR list refresh's client).
    silence: OnceLock<SilenceHandle>,
    /// `POST /v1/action`, once obd can run actions.
    actions: OnceLock<ActionHandle>,
    /// `GET /view/diff/<ws>`, once obd can read workspace diffs.
    diffs: OnceLock<DiffHandle>,
    /// The item store routes (`/gh/read`, `/gh/invalidate`), once obd holds the client they read through.
    gh: OnceLock<GhHandle>,
    /// `GET /pr-context`, once obd holds the bundle store.
    context: OnceLock<ContextHandle>,
    /// `GET /pr-checks`, once obd holds the PR batcher.
    batch: OnceLock<BatchHandle>,
    /// `POST /ci/logs`, once obd holds the rate gate it reads behind.
    ci: OnceLock<CiHandle>,
    /// `POST /refresh/worklist`, once obd holds the rate gate it reads behind.
    worklist: OnceLock<WorklistHandle>,
    /// `POST /refresh/top/<ws>`, once obd holds the rate gate it reads behind.
    top: OnceLock<TopHandle>,
    /// `POST /refresh/perf`, once obd rebuilds the perf views.
    perf: OnceLock<PerfHandle>,
    /// `GET /view/<path>`, once obd reads the views.
    view: OnceLock<ViewHandle>,
    /// The merged-PR sweep timer and `GET /sweep`, once obd runs the sweep.
    sweep: OnceLock<SweepHandle>,
    /// The keepers' timer (tabs, agent panes, the session-end reaper), once obd runs them.
    keep: OnceLock<KeepHandle>,
    /// `POST /watch/wake`, once obd can move the watch tick.
    wake: OnceLock<WakeHandle>,
    /// The agent session host, once obd runs it.
    sessions: OnceLock<SessionHandle>,
    /// The language server host, once obd runs it (`lsp.enabled`).
    lsp: OnceLock<LspHandle>,
    /// The daemon's own executable: an upgrade that deletes it leaves a daemon no client can trust to start work.
    worker_file: Option<PathBuf>,
    started: Instant,
    last_request: std::sync::Mutex<Instant>,
    draining: AtomicBool,
    shutdown: Notify,
}

impl Core {
    /// This daemon's process id.
    #[must_use]
    pub(crate) const fn pid(&self) -> u32 {
        self.pid
    }

    /// The event stream every request publishes to.
    #[must_use]
    pub const fn events(&self) -> &Events {
        &self.events
    }

    /// The TS server behind this daemon, when obd fronts one.
    #[must_use]
    pub(crate) const fn upstream(&self) -> Option<&Upstream> {
        self.upstream.as_ref()
    }

    #[must_use]
    pub fn new(id: BuildId, pid: u32, started: Instant, upstream: Option<Upstream>) -> Self {
        Self {
            id,
            pid,
            events: Events::from_clock(),
            upstream,
            prlist: OnceLock::new(),
            silence: OnceLock::new(),
            actions: OnceLock::new(),
            diffs: OnceLock::new(),
            gh: OnceLock::new(),
            context: OnceLock::new(),
            batch: OnceLock::new(),
            ci: OnceLock::new(),
            worklist: OnceLock::new(),
            top: OnceLock::new(),
            perf: OnceLock::new(),
            view: OnceLock::new(),
            sweep: OnceLock::new(),
            keep: OnceLock::new(),
            wake: OnceLock::new(),
            sessions: OnceLock::new(),
            lsp: OnceLock::new(),
            worker_file: None,
            started,
            last_request: std::sync::Mutex::new(started),
            draining: AtomicBool::new(false),
            shutdown: Notify::new(),
        }
    }

    /// Let obd answer `POST /refresh/prlist/*` from now on. The first service set stays.
    pub fn set_prlist(&self, handle: PrListHandle) {
        let _first = self.prlist.set(handle).is_ok();
    }

    /// Let obd answer `POST /refresh/silence` from now on. The first handle set stays.
    pub fn set_silence(&self, handle: SilenceHandle) {
        let _first = self.silence.set(handle).is_ok();
    }

    /// Let obd answer `POST /v1/action` from now on. The first handle set stays.
    pub fn set_actions(&self, handle: ActionHandle) {
        let _first = self.actions.set(handle).is_ok();
    }

    /// Let obd answer `GET /view/diff/<ws>` from now on. The first handle set stays.
    pub fn set_diffs(&self, handle: DiffHandle) {
        let _first = self.diffs.set(handle).is_ok();
    }

    /// The diff host, when obd answers the route.
    #[must_use]
    pub fn diffs(&self) -> Option<&DiffHandle> {
        self.diffs.get()
    }

    /// The action host, once installed.
    #[must_use]
    pub fn actions(&self) -> Option<&ActionHandle> {
        self.actions.get()
    }

    /// Let obd answer `/gh/read` and `/gh/invalidate` from now on. The first handle set stays.
    pub fn set_gh(&self, handle: GhHandle) {
        let _first = self.gh.set(handle).is_ok();
    }

    /// Let obd answer `GET /pr-context` from now on. The first handle set stays.
    pub fn set_context(&self, handle: ContextHandle) {
        let _first = self.context.set(handle).is_ok();
    }

    /// Let obd answer `GET /pr-checks` from now on. The first handle set stays.
    pub(crate) fn set_batch(&self, handle: BatchHandle) {
        let _first = self.batch.set(handle).is_ok();
    }

    /// Let obd answer `POST /ci/logs` from now on. The first handle set stays.
    pub(crate) fn set_ci(&self, handle: CiHandle) {
        let _first = self.ci.set(handle).is_ok();
    }

    /// Let obd refresh the work list from now on. The first handle set stays.
    pub(crate) fn set_worklist(&self, handle: WorklistHandle) {
        let _first = self.worklist.set(handle).is_ok();
    }

    /// Let obd refresh the top caches from now on. The first handle set stays.
    pub(crate) fn set_top(&self, handle: TopHandle) {
        let _first = self.top.set(handle).is_ok();
    }

    /// Let obd rebuild the perf views from now on. The first handle set stays.
    pub(crate) fn set_perf(&self, handle: PerfHandle) {
        let _first = self.perf.set(handle).is_ok();
    }

    /// Let obd build the views from now on. The first handle set stays.
    pub(crate) fn set_view(&self, handle: ViewHandle) {
        let _first = self.view.set(handle).is_ok();
    }

    /// Let obd run the merged-PR sweep from now on. The first handle set stays.
    pub(crate) fn set_sweep(&self, handle: SweepHandle) {
        let _first = self.sweep.set(handle).is_ok();
    }

    /// Let obd run the keepers from now on. The first handle set stays.
    pub(crate) fn set_keep(&self, handle: KeepHandle) {
        let _first = self.keep.set(handle).is_ok();
    }

    /// The keepers' timer, when obd runs them.
    #[must_use]
    pub(crate) fn keep(&self) -> Option<&KeepHandle> {
        self.keep.get()
    }

    /// Let obd wake the watch from now on. The first handle set stays.
    pub(crate) fn set_wake(&self, handle: WakeHandle) {
        let _first = self.wake.set(handle).is_ok();
    }

    /// The watch waker, when obd answers the route.
    #[must_use]
    pub(crate) fn wake(&self) -> Option<&WakeHandle> {
        self.wake.get()
    }

    /// The sweep timer, when obd runs the sweep.
    #[must_use]
    pub(crate) fn sweep(&self) -> Option<&SweepHandle> {
        self.sweep.get()
    }

    /// The view reader, when obd answers the route.
    #[must_use]
    pub(crate) fn view(&self) -> Option<&ViewHandle> {
        self.view.get()
    }

    /// The perf refresher, when obd answers the route.
    #[must_use]
    pub(crate) fn perf(&self) -> Option<&PerfHandle> {
        self.perf.get()
    }

    /// The top refresher, when obd answers the route.
    #[must_use]
    pub(crate) fn top(&self) -> Option<&TopHandle> {
        self.top.get()
    }

    /// The work list refresher, when obd answers the route.
    #[must_use]
    pub(crate) fn worklist(&self) -> Option<&WorklistHandle> {
        self.worklist.get()
    }

    /// The CI logs route, when obd answers it.
    #[must_use]
    pub(crate) fn ci(&self) -> Option<&CiHandle> {
        self.ci.get()
    }

    /// The PR checks route, when obd answers it.
    #[must_use]
    pub(crate) fn batch(&self) -> Option<&BatchHandle> {
        self.batch.get()
    }

    /// The PR context route, when obd answers it.
    #[must_use]
    pub fn context(&self) -> Option<&ContextHandle> {
        self.context.get()
    }

    /// The item store routes, when obd answers them.
    #[must_use]
    pub fn gh(&self) -> Option<&GhHandle> {
        self.gh.get()
    }

    /// Let obd host agent sessions from now on. The first handle set stays.
    pub fn set_sessions(&self, handle: SessionHandle) {
        let _first = self.sessions.set(handle).is_ok();
    }

    /// Let obd host language servers from now on. The first handle set stays.
    pub fn set_lsp(&self, handle: LspHandle) {
        let _first = self.lsp.set(handle).is_ok();
    }

    /// The language server host, when obd runs it.
    #[must_use]
    pub fn lsp(&self) -> Option<&LspHandle> {
        self.lsp.get()
    }

    /// The session host, when obd runs it.
    #[must_use]
    pub fn sessions(&self) -> Option<&SessionHandle> {
        self.sessions.get()
    }

    /// The mention scan, when obd answers it.
    #[must_use]
    pub fn silence(&self) -> Option<&SilenceHandle> {
        self.silence.get()
    }

    /// The PR list refresh, when obd answers it.
    #[must_use]
    pub fn prlist(&self) -> Option<&PrListHandle> {
        self.prlist.get()
    }

    /// Name the file whose removal means an upgrade replaced this daemon.
    #[must_use]
    pub fn with_worker_file(mut self, file: PathBuf) -> Self {
        self.worker_file = Some(file);
        self
    }

    /// Whether the worker file is gone.
    #[must_use]
    pub fn worker_gone(&self) -> bool {
        self.worker_file.as_ref().is_some_and(|func| !func.exists())
    }

    #[must_use]
    pub fn draining(&self) -> bool {
        self.draining.load(Ordering::SeqCst)
    }

    /// Stop answering new work and wake whoever waits on `drained`.
    pub fn drain(&self) {
        self.draining.store(true, Ordering::SeqCst);
        self.shutdown.notify_one();
    }

    /// Resolves once something called `drain`, even if it did so first.
    pub async fn drained(&self) {
        self.shutdown.notified().await;
    }

    fn touch(&self, now: Instant) {
        if let Ok(mut last) = self.last_request.lock() {
            *last = now;
        }
    }

    /// How long since the last request.
    #[must_use]
    pub fn idle_for(&self, now: Instant) -> Duration {
        self.last_request
            .lock()
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(*last))
    }

    /// What a client reads before it trusts this daemon: who it is and which executable it runs.
    /// `exeReplaced` is true when the file this process runs from was deleted or replaced on disk.
    #[must_use]
    pub fn identity(&self, now: Instant) -> Value {
        let uptime = now.saturating_duration_since(self.started);
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        let started_at = u64::try_from(wall.saturating_sub(uptime).as_millis()).unwrap_or(0);
        let (exe, deleted) = running_exe();
        let replaced = deleted || self.worker_gone();
        json!({
            "version": self.id.version,
            "buildTime": self.id.build_time,
            "protocol": PROTOCOL,
            "pid": self.pid,
            "startedAtMs": started_at,
            "exe": exe,
            "exeReplaced": replaced,
        })
    }

    /// `GET /status`: the upstream's own status when it answered, with this daemon's identity over it. The daemon is what
    /// a client reached, so its version, pid, uptime, draining and subscribers are the ones that count.
    #[must_use]
    pub fn status(&self, now: Instant, upstream: Option<Value>) -> Value {
        let uptime_ms = u64::try_from(now.saturating_duration_since(self.started).as_millis())
            .unwrap_or(u64::MAX);
        let mut body = match upstream {
            Some(Value::Object(item)) => item,
            _ => serde_json::Map::new(),
        };
        body.insert("version".into(), json!(self.id.version));
        body.insert("pid".into(), json!(self.pid));
        body.insert("uptimeMs".into(), json!(uptime_ms));
        body.insert("draining".into(), json!(self.draining()));
        body.insert("subscribers".into(), json!(self.events.count()));
        Value::Object(body)
    }
}

/// The path this process runs from, and whether its file was deleted or replaced (Linux marks that in the link).
fn running_exe() -> (Option<String>, bool) {
    let Ok(path) = std::fs::read_link("/proc/self/exe") else {
        return (None, false);
    };
    let text = path.to_string_lossy();
    let name = text.trim_end_matches(" (deleted)");
    (Some(name.to_owned()), name.len() != text.len())
}

/// A status and a JSON body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: String,
}

impl Reply {
    #[must_use]
    pub fn json(status: u16, body: &Value) -> Self {
        Self {
            status,
            body: body.to_string(),
        }
    }
}

/// Where a request goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Answered here, whole.
    Reply(Reply),
    /// `GET /status`.
    Status,
    /// `GET /events`: an SSE stream.
    Events,
    /// `POST /refresh/prlist/<prs|reviews>`, read in obd; only once the service is installed.
    PrList,
    /// `POST /refresh/silence`, the mention scan read in obd; only once the scan is installed.
    Silence,
    /// `POST /v1/action`, a mutation a frontend forwards; only once the action host is installed.
    Action,
    /// `GET /view/diff/<ws>` and `/view/local/<ws>`, the worktree reads; only once the diff host is installed.
    DiffView,
    /// `POST /gh/read`, read through obd's item store; only once it is installed.
    GhRead,
    /// `POST /gh/invalidate`; only once the item store is installed.
    GhInvalidate,
    /// `GET /pr-context`, the bundle read in obd; only once the store is installed.
    PrContext,
    /// `GET /pr-checks`, the PR batch read in obd; only once the batcher is installed.
    PrChecks,
    /// `POST /ci/logs`, a CI log read in obd; only once the gate is installed.
    CiLogs,
    /// `POST /refresh/worklist`, the work list refresh in obd; only once the refresher is installed.
    Worklist,
    /// `POST /refresh/top/<ws>`, a top refresh in obd; only once the refresher is installed.
    Top,
    /// `POST /refresh/perf`, a perf rebuild in obd; only once the refresher is installed.
    Perf,
    /// `GET /view/<path>` for a view obd builds, once the reader is installed.
    View,
    /// `POST /button/press/<ws>/<repo>/<id>`, a top-pane button resolved and run by obd; once the reader is installed.
    Press,
    /// `GET /sweep`, whether obd runs the sweep; only once the timer is installed.
    Sweep,
    /// `POST /watch/expire`, once obd holds the PR list refresh.
    WatchExpire,
    /// `POST /watch/wake`, once obd can move the watch tick.
    WatchWake,
    /// `POST /agent/ensure/<ws>`, the session of a workspace's agent or an orchestration tab started in the session host; once obd runs both it and the views.
    AgentEnsure,
    /// `/session/*`, the agent session host; only once obd runs it.
    Session(Call),
    /// `/lsp/*`, the language server host; only once obd runs it.
    Lsp(lsp_route::Call),
    /// Everything else goes to the TS server.
    Proxy,
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// The answer that refuses a call before routing: an upgraded-away daemon, or a caller of another build.
fn refusal(core: &Core, path: &str, headers: &HeaderMap) -> Option<Route> {
    // `/status` reads no worker, so it keeps answering and `overbridge server status` still works until the daemon exits
    if path != "/status" && core.worker_gone() {
        // an upgrade deleted this daemon's files: go, and the caller's next call starts the installed version
        if !core.draining() {
            tracing::warn!("daemon code was removed by an upgrade; exiting");
            core.drain();
        }
        return Some(Route::Reply(Reply::json(
            503,
            &json!({ "error": "server code was removed by an upgrade; restarting" }),
        )));
    }

    if let Some(theirs) = header(headers, VERSION_HEADER)
        .filter(|value| !value.is_empty() && *value != core.id.version)
    {
        let client = BuildId {
            version: theirs.to_owned(),
            build_time: parse_build_time(header(headers, BUILD_HEADER)),
        };
        if should_replace(&client, &core.id) {
            core.drain();
        }
        return Some(Route::Reply(Reply::json(
            409,
            &json!({ "error": "version mismatch", "server": core.id.version, "client": theirs }),
        )));
    }

    None
}

/// The handshake, answered before any gate so a client of any build can read who this daemon is.
fn hello_route(core: &Core, method: &Method, path: &str, now: Instant) -> Option<Route> {
    (method == Method::GET && path == HELLO)
        .then(|| Route::Reply(Reply::json(200, &core.identity(now))))
}

/// `POST /gh/read` and `POST /gh/invalidate`, once obd holds the item store.
fn gh_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    core.gh()?;
    match (method, path) {
        (&Method::POST, GH_READ) => Some(Route::GhRead),
        (&Method::POST, GH_INVALIDATE) => Some(Route::GhInvalidate),
        _ => None,
    }
}

/// `POST /agent/ensure/<ws>`, once obd runs the views and the session host.
fn agent_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    (method == Method::POST
        && core.view().is_some()
        && core.sessions().is_some()
        && crate::agent_run::named(path).is_some())
    .then_some(Route::AgentEnsure)
}

/// The reads and refreshes obd answers once it holds what each needs.
fn read_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::GET, PR_CONTEXT) if core.context().is_some() => Some(Route::PrContext),
        (&Method::GET, PR_CHECKS) if core.batch().is_some() => Some(Route::PrChecks),
        (&Method::POST, CI_LOGS) if core.ci().is_some() => Some(Route::CiLogs),
        (&Method::POST, WORKLIST) if core.worklist().is_some() => Some(Route::Worklist),
        (&Method::POST, PERF) if core.perf().is_some() => Some(Route::Perf),
        (&Method::GET, SWEEP) if core.sweep().is_some() => Some(Route::Sweep),
        _ => pane_route(core, method, path),
    }
}

/// The pane views, button presses and top reads obd answers once it holds what each needs.
fn pane_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::GET, item) if core.view().is_some() && view_of(item).is_some() => {
            Some(Route::View)
        }
        (&Method::POST, item)
            if core.view().is_some() && item.starts_with(crate::button_run::PREFIX) =>
        {
            Some(Route::Press)
        }
        (&Method::POST, item) if core.top().is_some() && item.starts_with(TOP_PREFIX) => {
            Some(Route::Top)
        }
        _ => None,
    }
}

/// The webhook hints obd answers once it holds what each needs.
fn watch_hint_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::POST, WATCH_EXPIRE) if core.prlist().is_some() => Some(Route::WatchExpire),
        (&Method::POST, WATCH_WAKE) if core.wake().is_some() => Some(Route::WatchWake),
        _ => None,
    }
}

/// Whether `path` is a view that reads the worktrees: a diff or the local-only work.
fn reads_worktrees(path: &str) -> bool {
    diff_of(path).is_some() || local_of(path).is_some()
}

/// Pick the route.
///
/// A caller of another build gets a 409; only one of a newer build also makes this daemon go, so builds
/// running side by side (an older pane that outlived an upgrade, a dev checkout) cannot keep killing each other's daemon.
#[must_use]
pub fn route(core: &Core, method: &Method, path: &str, headers: &HeaderMap, now: Instant) -> Route {
    core.touch(now);

    if let Some(refused) =
        hello_route(core, method, path, now).or_else(|| refusal(core, path, headers))
    {
        return refused;
    }

    if let Some(found) = gh_route(core, method, path)
        .or_else(|| agent_route(core, method, path))
        .or_else(|| read_route(core, method, path))
        .or_else(|| watch_hint_route(core, method, path))
    {
        return found;
    }

    match (method, path) {
        (&Method::GET, "/status") => Route::Status,
        (&Method::GET, "/events") => Route::Events,
        // only obd publishes events; a fronted server is not asked either
        (_, "/events/publish") => Route::Reply(Reply::json(404, &json!({ "error": "not found" }))),
        (&Method::POST, item) if core.prlist().is_some() && is_route(item) => Route::PrList,
        (&Method::POST, SILENCE_ROUTE) if core.silence().is_some() => Route::Silence,
        (&Method::POST, ob_action::ROUTE) if core.actions().is_some() => Route::Action,
        (&Method::GET, item) if core.diffs().is_some() && reads_worktrees(item) => Route::DiffView,
        (_, item) if core.sessions().is_some() && session_route::is_route(item) => {
            session_route::parse(method, item).map_or_else(
                || Route::Reply(Reply::json(404, &json!({ "error": "not found" }))),
                Route::Session,
            )
        }
        (_, item) if core.lsp().is_some() && lsp_route::is_route(item) => {
            lsp_route::parse(method, item).map_or_else(
                || Route::Reply(Reply::json(404, &json!({ "error": "not found" }))),
                Route::Lsp,
            )
        }
        _ if core.upstream.is_some() => Route::Proxy,
        _ => Route::Reply(Reply::json(404, &json!({ "error": "not found" }))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hyper::header::{HeaderName, HeaderValue};
    use rstest::rstest;

    fn id(version: &str, build_time: Option<f64>) -> BuildId {
        BuildId {
            version: version.to_owned(),
            build_time,
        }
    }

    fn core(version: &str, build_time: Option<f64>, upstream: bool) -> Core {
        let up = upstream.then(|| Upstream::new("/s".into(), "/p".into(), vec![]));
        Core::new(id(version, build_time), 42, Instant::now(), up)
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut handle = HeaderMap::new();
        for (key, value) in pairs {
            handle.insert(
                HeaderName::from_bytes(key.as_bytes()).unwrap(),
                HeaderValue::from_str(value).unwrap(),
            );
        }
        handle
    }

    fn go(item: &Core, method: &Method, path: &str, sent: &[(&str, &str)]) -> Route {
        route(item, method, path, &headers(sent), Instant::now())
    }

    // (server version, server build time, client headers, expected drained)
    #[rstest]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1001")], true)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "999")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1000")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2")], false)]
    #[case("v1", Some(1000.0), &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "soon")], false)]
    #[case("v1", None, &[(VERSION_HEADER, "v2"), (BUILD_HEADER, "1001")], false)]
    #[case("v1.49.0", None, &[(VERSION_HEADER, "v1.54.0")], true)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "v1.49.0")], false)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "3870b2a")], false)]
    #[case("v1.54.0", None, &[(VERSION_HEADER, "dev")], false)]
    #[case("dev", Some(1000.0), &[(VERSION_HEADER, "v1.54.0"), (BUILD_HEADER, "999")], false)]
    #[case("dev", Some(1000.0), &[(VERSION_HEADER, "v1.54.0"), (BUILD_HEADER, "1500")], true)]
    #[case("v1.54.0", Some(1000.0), &[(VERSION_HEADER, "dev"), (BUILD_HEADER, "1500")], true)]
    fn another_build_gets_a_409_and_only_a_newer_one_drains(
        #[case] version: &str,
        #[case] build: Option<f64>,
        #[case] sent: &[(&str, &str)],
        #[case] drained: bool,
    ) {
        let item = core(version, build, true);
        let Route::Reply(reply) = go(&item, &Method::POST, "/refresh/top/w1", sent) else {
            panic!("not a reply: {sent:?}")
        };
        assert_eq!(reply.status, 409, "{sent:?}");
        assert_eq!(item.draining(), drained, "{sent:?}");
    }

    #[test]
    fn conflict_body_names_both_builds() {
        let item = core("v1", None, false);
        let Route::Reply(reply) = go(&item, &Method::GET, "/status", &[(VERSION_HEADER, "v2")])
        else {
            panic!("not a reply")
        };
        // compared as values: key order depends on whether a sibling crate turns on serde_json's `preserve_order`
        assert_eq!(
            serde_json::from_str::<Value>(&reply.body).unwrap(),
            json!({ "client": "v2", "error": "version mismatch", "server": "v1" })
        );
    }

    #[rstest]
    #[case(&[])]
    #[case(&[(VERSION_HEADER, "v1")])]
    #[case(&[(VERSION_HEADER, "")])]
    fn same_or_unversioned_clients_pass_the_gate(#[case] sent: &[(&str, &str)]) {
        assert_eq!(
            go(&core("v1", None, true), &Method::GET, "/status", sent),
            Route::Status
        );
    }

    #[rstest]
    #[case(Method::GET, "/status", true, Route::Status)]
    #[case(Method::GET, "/events", true, Route::Events)]
    #[case(Method::POST, "/events/publish", true, Route::Reply(Reply { status: 404, body: r#"{"error":"not found"}"#.to_owned() }))]
    #[case(Method::POST, "/refresh/top/w1", true, Route::Proxy)]
    #[case(Method::POST, "/status", true, Route::Proxy)]
    #[case(Method::GET, "/sweep", true, Route::Proxy)]
    #[case(Method::GET, "/nope", false, Route::Reply(Reply { status: 404, body: r#"{"error":"not found"}"#.to_owned() }))]
    #[case(Method::POST, "/status", false, Route::Reply(Reply { status: 404, body: r#"{"error":"not found"}"#.to_owned() }))]
    fn routes(
        #[case] method: Method,
        #[case] path: &str,
        #[case] upstream: bool,
        #[case] want: Route,
    ) {
        assert_eq!(go(&core("v1", None, upstream), &method, path, &[]), want);
    }

    #[test]
    fn hello_answers_any_build_and_a_draining_or_removed_daemon() {
        let item = core("v2.2.0", Some(1000.0), false);
        let Route::Reply(reply) = go(&item, &Method::GET, HELLO, &[(VERSION_HEADER, "v9")]) else {
            panic!("hello must be a reply");
        };
        assert_eq!(reply.status, 200);
        let body: Value = serde_json::from_str(&reply.body).unwrap();
        assert_eq!(body["version"], "v2.2.0");
        assert_eq!(body["buildTime"], 1000.0);
        assert_eq!(body["protocol"], 1);
        assert_eq!(body["pid"], 42);
        assert_eq!(body["exeReplaced"], false);
        assert!(!item.draining(), "reading hello never drains");
    }

    #[test]
    fn status_puts_the_daemons_identity_over_the_upstreams() {
        let started = Instant::now();
        let item = Core::new(id("v1", None), 42, started, None);
        let upstream = json!({ "version": "v0", "pid": 7, "hits": 3, "keys": { "top:w1": { "hits": 1 } }, "subscribers": 9 });
        let text = item.status(started + Duration::from_millis(1500), Some(upstream));
        assert_eq!(
            text,
            json!({ "draining": false, "hits": 3, "keys": { "top:w1": { "hits": 1 } }, "pid": 42, "subscribers": 0, "uptimeMs": 1500, "version": "v1" })
        );
    }

    #[test]
    fn status_without_an_upstream_answer_is_the_daemons_own() {
        let started = Instant::now();
        let item = Core::new(id("v1", None), 42, started, None);
        assert_eq!(
            item.status(started, None),
            json!({ "draining": false, "pid": 42, "subscribers": 0, "uptimeMs": 0, "version": "v1" })
        );
        assert_eq!(
            item.status(started, Some(json!("not an object"))),
            item.status(started, None)
        );
    }

    #[test]
    fn a_removed_worker_file_is_a_503_for_everything_but_status_and_drains_once() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("obd");
        std::fs::write(&file, b"x").unwrap();
        let item = core("v1", None, true).with_worker_file(file.clone());
        assert_eq!(go(&item, &Method::GET, "/sweep", &[]), Route::Proxy);
        assert!(!item.draining());

        std::fs::remove_file(&file).unwrap();
        let gone = Route::Reply(Reply {
            status: 503,
            body: r#"{"error":"server code was removed by an upgrade; restarting"}"#.to_owned(),
        });
        assert_eq!(go(&item, &Method::GET, "/sweep", &[]), gone);
        assert!(item.draining());
        assert_eq!(go(&item, &Method::POST, "/refresh/top/w1", &[]), gone);
        assert_eq!(go(&item, &Method::GET, "/status", &[]), Route::Status);
    }

    #[test]
    fn the_gone_check_comes_before_the_version_gate() {
        let dir = tempfile::tempdir().unwrap();
        let item = core("v1", None, true).with_worker_file(dir.path().join("missing"));
        let Route::Reply(reply) = go(&item, &Method::GET, "/sweep", &[(VERSION_HEADER, "v2")])
        else {
            panic!("expected a reply");
        };
        assert_eq!(reply.status, 503);
    }

    #[test]
    fn idle_time_counts_from_the_last_request() {
        let t0 = Instant::now();
        let item = Core::new(id("v1", None), 1, t0, None);
        assert_eq!(
            item.idle_for(t0 + Duration::from_secs(30)),
            Duration::from_secs(30)
        );
        let reply = route(
            &item,
            &Method::GET,
            "/status",
            &HeaderMap::new(),
            t0 + Duration::from_secs(30),
        );
        assert_eq!(reply, Route::Status);
        assert_eq!(
            item.idle_for(t0 + Duration::from_secs(40)),
            Duration::from_secs(10)
        );
    }
}
