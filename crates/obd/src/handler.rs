//! What the daemon answers, with no socket in sight: the version gate and each request's route.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use hyper::Method;
use hyper::header::HeaderMap;
use ob_gh::GhClient;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::action_run::ActionHandle;
use crate::analytics_run::{AnalyticsHandle, ROUTE as ANALYTICS};
use crate::apps_usage::UsageLease;
use crate::batch_run::{BatchHandle, ROUTE as PR_CHECKS};
use crate::checkout_view::CheckoutLease;
use crate::ci_run::{CiHandle, ROUTE as CI_LOGS};
use crate::context_run::{ContextHandle, ROUTE as PR_CONTEXT};
use crate::diff_run::{DiffHandle, diff_of};
use crate::events::Events;
use crate::gh_run::{GhHandle, INVALIDATE as GH_INVALIDATE, READ as GH_READ};
use crate::history_run::ROUTE as HISTORY;
use crate::keep_run::KeepHandle;
use crate::live::MachineStore;
use crate::local_run::local_of;
use crate::lsp_route;
use crate::lsp_run::LspHandle;
use crate::menu_run::menu_of;
use crate::meter::InFlight;
use crate::pane_run::PaneHandle;
use crate::perf_run::{PerfHandle, ROUTE as PERF};
use crate::perf_view::UsageStore;
use crate::pr_diff_run::{PATH as PR_DIFF, PrDiffHandle};
use crate::pr_threads_run::PATH as PR_THREADS;
use crate::prlist_run::{PrListHandle, is_route};
use crate::prlist_store::{self, PrListStore};
use crate::schedule_run::ScheduleHandle;
use crate::session_route::{self, Call};
use crate::session_run::SessionHandle;
use crate::silence_run::{ROUTE as SILENCE_ROUTE, SilenceHandle};
use crate::sweep_run::{ROUTE as SWEEP, SweepHandle};
use crate::ticket_run::TicketHandle;
use crate::top_run::{ROUTE_PREFIX as TOP_PREFIX, TopHandle};
use crate::top_store::{self, TopStore};
use crate::upstream::Upstream;
use crate::version::{BuildId, PROTOCOL, should_replace};
use crate::view_run::{ViewHandle, view_of};
use crate::watch_route::{EXPIRE as WATCH_EXPIRE, WAKE as WATCH_WAKE, WakeHandle};
use crate::window::Windows;
use crate::worklist_run::{ROUTE as WORKLIST, WorklistHandle};
use crate::worklist_store::{RESULT_ROUTE as WORKLIST_RESULT, WorklistStore, WorklistStores};

pub use ob_daemon_proto::wire::{BUILD_HEADER, HELLO, Reply, VERSION_HEADER};

/// A daemon with no request for this long, and nothing open, exits.
pub const IDLE_EXIT: Duration = Duration::from_mins(10);

/// Who this daemon is, and whether it is on its way out.
#[derive(Debug)]
pub struct Core {
    id: BuildId,
    pid: u32,
    events: Events,
    windows: Windows,
    /// None means obd answers alone (the sidecar).
    upstream: Option<Upstream>,
    /// The TS server answers when obd has no service.
    prlist: OnceLock<PrListHandle>,
    /// Shares the PR list refresh's client.
    silence: OnceLock<SilenceHandle>,
    actions: OnceLock<ActionHandle>,
    diffs: OnceLock<DiffHandle>,
    gh: OnceLock<GhHandle>,
    rest: OnceLock<GhClient>,
    context: OnceLock<ContextHandle>,
    pr_diff: OnceLock<PrDiffHandle>,
    tickets: OnceLock<TicketHandle>,
    batch: OnceLock<BatchHandle>,
    ci: OnceLock<CiHandle>,
    worklist: OnceLock<WorklistHandle>,
    top: OnceLock<TopHandle>,
    perf: OnceLock<PerfHandle>,
    usage: UsageStore,
    apps_usage: UsageLease,
    checkouts: CheckoutLease,
    worklist_stores: WorklistStores,
    prlists: PrListStore,
    tops: TopStore,
    machine: Arc<MachineStore>,
    view: OnceLock<ViewHandle>,
    sweep: OnceLock<SweepHandle>,
    /// Tabs, agent panes and the session-end reaper.
    keep: OnceLock<KeepHandle>,
    schedules: OnceLock<ScheduleHandle>,
    pane: OnceLock<PaneHandle>,
    analytics: OnceLock<AnalyticsHandle>,
    wake: OnceLock<WakeHandle>,
    sessions: OnceLock<SessionHandle>,
    /// Set when `lsp.enabled`.
    lsp: OnceLock<LspHandle>,
    /// Set when `gui-chat.sessions`.
    chat: OnceLock<crate::chat_route::Host>,
    /// An upgrade that deletes this executable leaves a daemon no client can trust to start work.
    worker_file: Option<PathBuf>,
    started: Instant,
    last_request: std::sync::Mutex<Instant>,
    in_flight: InFlight,
    draining: AtomicBool,
    shutdown: Notify,
}

impl Core {
    #[must_use]
    pub(crate) const fn pid(&self) -> u32 {
        self.pid
    }

    /// The connected GUI windows.
    #[must_use]
    pub const fn windows(&self) -> &Windows {
        &self.windows
    }

    /// The event stream every request publishes to.
    #[must_use]
    pub const fn events(&self) -> &Events {
        &self.events
    }

    #[must_use]
    pub(crate) const fn upstream(&self) -> Option<&Upstream> {
        self.upstream.as_ref()
    }

    pub(crate) fn stamp(&self) -> Option<String> {
        self.id.stamp()
    }

    #[must_use]
    pub fn new(id: BuildId, pid: u32, started: Instant, upstream: Option<Upstream>) -> Self {
        Self {
            id,
            pid,
            events: Events::from_clock(),
            windows: Windows::default(),
            upstream,
            prlist: OnceLock::new(),
            silence: OnceLock::new(),
            actions: OnceLock::new(),
            diffs: OnceLock::new(),
            gh: OnceLock::new(),
            rest: OnceLock::new(),
            context: OnceLock::new(),
            pr_diff: OnceLock::new(),
            tickets: OnceLock::new(),
            batch: OnceLock::new(),
            ci: OnceLock::new(),
            worklist: OnceLock::new(),
            top: OnceLock::new(),
            perf: OnceLock::new(),
            usage: UsageStore::default(),
            apps_usage: UsageLease::default(),
            checkouts: CheckoutLease::default(),
            worklist_stores: WorklistStores::default(),
            prlists: PrListStore::default(),
            tops: TopStore::default(),
            machine: Arc::default(),
            view: OnceLock::new(),
            sweep: OnceLock::new(),
            keep: OnceLock::new(),
            schedules: OnceLock::new(),
            pane: OnceLock::new(),
            analytics: OnceLock::new(),
            wake: OnceLock::new(),
            sessions: OnceLock::new(),
            lsp: OnceLock::new(),
            chat: OnceLock::new(),
            worker_file: None,
            started,
            last_request: std::sync::Mutex::new(started),
            in_flight: InFlight::default(),
            draining: AtomicBool::new(false),
            shutdown: Notify::new(),
        }
    }

    /// Answer `POST /refresh/prlist/*` in obd; the first service set stays.
    pub fn set_prlist(&self, handle: PrListHandle) {
        let _first = self.prlist.set(handle).is_ok();
    }

    /// Answer `POST /refresh/silence` in obd; the first handle set stays.
    pub fn set_silence(&self, handle: SilenceHandle) {
        let _first = self.silence.set(handle).is_ok();
    }

    /// Answer `POST /v1/action` in obd; the first handle set stays.
    pub fn set_actions(&self, handle: ActionHandle) {
        let _first = self.actions.set(handle).is_ok();
    }

    /// Answer `GET /view/diff/<ws>` in obd; the first handle set stays.
    pub fn set_diffs(&self, handle: DiffHandle) {
        let _first = self.diffs.set(handle).is_ok();
    }

    #[must_use]
    pub fn diffs(&self) -> Option<&DiffHandle> {
        self.diffs.get()
    }

    #[must_use]
    pub fn actions(&self) -> Option<&ActionHandle> {
        self.actions.get()
    }

    /// Answer `/gh/read` and `/gh/invalidate` in obd; the first handle set stays.
    pub fn set_gh(&self, handle: GhHandle) {
        let _first = self.gh.set(handle).is_ok();
    }

    /// The client the watch reads GitHub's REST API through; the first one set stays.
    pub(crate) fn set_rest(&self, client: GhClient) {
        let _first = self.rest.set(client).is_ok();
    }

    pub(crate) fn rest(&self) -> Option<&GhClient> {
        self.rest.get()
    }

    /// Answer `GET /pr-context` in obd; the first handle set stays.
    pub fn set_context(&self, handle: ContextHandle) {
        let _first = self.context.set(handle).is_ok();
    }

    pub(crate) fn set_pr_diff(&self, handle: PrDiffHandle) {
        let _first = self.pr_diff.set(handle).is_ok();
    }

    pub(crate) fn pr_diff(&self) -> Option<&PrDiffHandle> {
        self.pr_diff.get()
    }

    /// Answer `GET /view/ticket` in obd; the first handle set stays.
    pub(crate) fn set_tickets(&self, handle: TicketHandle) {
        let _first = self.tickets.set(handle).is_ok();
    }

    pub(crate) fn tickets(&self) -> Option<&TicketHandle> {
        self.tickets.get()
    }

    /// Answer `GET /pr-checks` in obd; the first handle set stays.
    pub(crate) fn set_batch(&self, handle: BatchHandle) {
        let _first = self.batch.set(handle).is_ok();
    }

    /// Answer `POST /ci/logs` in obd; the first handle set stays.
    pub(crate) fn set_ci(&self, handle: CiHandle) {
        let _first = self.ci.set(handle).is_ok();
    }

    /// Refresh the work list in obd; the first handle set stays.
    pub(crate) fn set_worklist(&self, handle: WorklistHandle) {
        let _first = self.worklist.set(handle).is_ok();
    }

    /// Refresh the top caches in obd; the first handle set stays.
    pub(crate) fn set_top(&self, handle: TopHandle) {
        let _first = self.top.set(handle).is_ok();
    }

    /// Rebuild the perf views in obd; the first handle set stays.
    pub(crate) fn set_perf(&self, handle: PerfHandle) {
        let _first = self.perf.set(handle).is_ok();
    }

    /// Build the views in obd; the first handle set stays.
    pub(crate) fn set_view(&self, handle: ViewHandle) {
        let _first = self.view.set(handle).is_ok();
    }

    /// Run the merged-PR sweep in obd; the first handle set stays.
    pub(crate) fn set_sweep(&self, handle: SweepHandle) {
        let _first = self.sweep.set(handle).is_ok();
    }

    /// Run the keepers in obd; the first handle set stays.
    pub(crate) fn set_analytics(&self, handle: AnalyticsHandle) {
        let _first = self.analytics.set(handle).is_ok();
    }

    #[must_use]
    pub(crate) fn analytics(&self) -> Option<&AnalyticsHandle> {
        self.analytics.get()
    }

    /// Run the sidebar's duties in obd; the first handle set stays.
    pub(crate) fn set_pane(&self, handle: PaneHandle) {
        let _first = self.pane.set(handle).is_ok();
    }

    #[must_use]
    pub(crate) fn pane(&self) -> Option<&PaneHandle> {
        self.pane.get()
    }

    pub(crate) fn set_keep(&self, handle: KeepHandle) {
        let _first = self.keep.set(handle).is_ok();
    }

    #[must_use]
    pub(crate) fn keep(&self) -> Option<&KeepHandle> {
        self.keep.get()
    }

    pub(crate) fn set_schedules(&self, handle: ScheduleHandle) {
        let _first = self.schedules.set(handle).is_ok();
    }

    #[must_use]
    pub(crate) fn schedules(&self) -> Option<&ScheduleHandle> {
        self.schedules.get()
    }

    /// Wake the watch in obd; the first handle set stays.
    pub(crate) fn set_wake(&self, handle: WakeHandle) {
        let _first = self.wake.set(handle).is_ok();
    }

    #[must_use]
    pub(crate) fn wake(&self) -> Option<&WakeHandle> {
        self.wake.get()
    }

    #[must_use]
    pub(crate) fn sweep(&self) -> Option<&SweepHandle> {
        self.sweep.get()
    }

    #[must_use]
    pub(crate) fn view(&self) -> Option<&ViewHandle> {
        self.view.get()
    }

    #[must_use]
    pub(crate) fn perf(&self) -> Option<&PerfHandle> {
        self.perf.get()
    }

    #[must_use]
    pub(crate) const fn usage(&self) -> &UsageStore {
        &self.usage
    }

    #[must_use]
    pub(crate) const fn machine(&self) -> &Arc<MachineStore> {
        &self.machine
    }

    #[must_use]
    pub(crate) fn top(&self) -> Option<&TopHandle> {
        self.top.get()
    }

    #[must_use]
    pub(crate) const fn checkouts(&self) -> &CheckoutLease {
        &self.checkouts
    }

    #[must_use]
    pub(crate) const fn apps_usage(&self) -> &UsageLease {
        &self.apps_usage
    }

    #[must_use]
    pub(crate) const fn worklist_store(&self) -> &WorklistStore {
        self.worklist_stores.of(None)
    }

    pub(crate) const fn worklist_stores(&self) -> &WorklistStores {
        &self.worklist_stores
    }

    #[must_use]
    pub const fn tops(&self) -> &TopStore {
        &self.tops
    }

    #[must_use]
    pub const fn prlists(&self) -> &PrListStore {
        &self.prlists
    }

    #[must_use]
    pub(crate) fn worklist(&self) -> Option<&WorklistHandle> {
        self.worklist.get()
    }

    #[must_use]
    pub(crate) fn ci(&self) -> Option<&CiHandle> {
        self.ci.get()
    }

    #[must_use]
    pub(crate) fn batch(&self) -> Option<&BatchHandle> {
        self.batch.get()
    }

    #[must_use]
    pub fn context(&self) -> Option<&ContextHandle> {
        self.context.get()
    }

    #[must_use]
    pub fn gh(&self) -> Option<&GhHandle> {
        self.gh.get()
    }

    /// Host agent sessions in obd; the first handle set stays.
    pub fn set_sessions(&self, handle: SessionHandle) {
        let _first = self.sessions.set(handle).is_ok();
    }

    /// Host language servers in obd; the first handle set stays.
    pub fn set_lsp(&self, handle: LspHandle) {
        let _first = self.lsp.set(handle).is_ok();
    }

    #[must_use]
    pub fn lsp(&self) -> Option<&LspHandle> {
        self.lsp.get()
    }

    /// Drive message-stream sessions in obd; the first host set stays.
    pub fn set_chat(&self, host: crate::chat_route::Host) {
        let _first = self.chat.set(host).is_ok();
    }

    #[must_use]
    pub fn chat(&self) -> Option<&crate::chat_route::Host> {
        self.chat.get()
    }

    #[must_use]
    pub fn sessions(&self) -> Option<&SessionHandle> {
        self.sessions.get()
    }

    #[must_use]
    pub fn silence(&self) -> Option<&SilenceHandle> {
        self.silence.get()
    }

    #[must_use]
    pub fn prlist(&self) -> Option<&PrListHandle> {
        self.prlist.get()
    }

    /// Removal of this file means an upgrade replaced the daemon.
    #[must_use]
    pub fn with_worker_file(mut self, file: PathBuf) -> Self {
        self.worker_file = Some(file);
        self
    }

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

    /// Resolves once something calls `drain`, even if it did so first.
    pub async fn drained(&self) {
        self.shutdown.notified().await;
    }

    fn touch(&self, now: Instant) {
        if let Ok(mut last) = self.last_request.lock() {
            *last = now;
        }
    }

    #[must_use]
    pub fn idle_for(&self, now: Instant) -> Duration {
        self.last_request
            .lock()
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(*last))
    }

    /// What a client reads before it trusts this daemon. `exeReplaced` is true when the file this
    /// process runs from was deleted or replaced on disk.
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

    pub(crate) const fn in_flight(&self) -> &InFlight {
        &self.in_flight
    }

    /// `GET /status`: the upstream's status when it answered, with this daemon's identity over it:
    /// the client reached the daemon, so its version, pid, uptime, draining and subscribers count.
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

/// The path this process runs from, and whether its file was deleted or replaced (Linux marks that
/// in the link).
fn running_exe() -> (Option<String>, bool) {
    let Ok(path) = std::fs::read_link("/proc/self/exe") else {
        return (None, false);
    };
    let text = path.to_string_lossy();
    let name = text.trim_end_matches(" (deleted)");
    (Some(name.to_owned()), name.len() != text.len())
}

/// Where a request goes. An obd route is picked only once what answers it is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Answered whole.
    Reply(Reply),
    Status,
    /// An SSE stream.
    Events,
    /// `POST /refresh/prlist/<prs|reviews>`.
    PrList,
    /// `POST /refresh/silence`, the mention scan.
    Silence,
    /// `POST /v1/action`, a mutation a frontend forwards.
    Action,
    /// `GET /view/diff/<ws>`, `/view/local/<ws>` and `/view/providers/<ws>/<repo>`, the worktree reads.
    DiffView,
    /// `POST /gh/read`, through the item store.
    GhRead,
    /// `POST /gh/invalidate`.
    GhInvalidate,
    /// `GET /pr-context`.
    PrContext,
    /// `GET /pr-checks`.
    PrChecks,
    /// `POST /ci/logs`.
    CiLogs,
    /// `POST /refresh/worklist`.
    Worklist,
    WorklistResult,
    PrListRows,
    PrListResult,
    TopData,
    TopResult,
    /// `POST /refresh/top/<ws>`.
    Top,
    /// `POST /refresh/perf`.
    Perf,
    /// `GET /view/<path>` for a view obd builds.
    View,
    /// `POST /button/press/<ws>/<repo>/<id>`, a top-pane button.
    Press,
    /// `GET /sweep`, whether obd runs the sweep.
    Sweep,
    Analytics,
    History,
    /// `POST /watch/expire`, which needs the PR list refresh.
    WatchExpire,
    /// `POST /watch/wake`.
    WatchWake,
    /// `POST /agent/ensure/<ws>`, for a workspace's agent or an orchestration tab; needs both the
    /// session host and the views.
    AgentEnsure,
    /// `/session/*`, the agent session host.
    Session(Call),
    /// `/lsp/*`, the language server host.
    Lsp(lsp_route::Call),
    /// `/chat/<ws>/*` and `/view/chat/<ws>`, the message-stream sessions.
    Chat(crate::chat_route::Call),
    /// Everything else goes to the TS server.
    Proxy,
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

/// Refuses before routing: an upgraded-away daemon, or a caller of another build.
fn refusal(core: &Core, path: &str, headers: &HeaderMap) -> Option<Route> {
    // `/status` reads no worker, so it answers until exit and `overbridge server status` works
    if path != "/status" && core.worker_gone() {
        // an upgrade deleted this daemon's files: go, and the caller's next call starts the
        // installed version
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
            build_time: BuildId::parse_time(header(headers, BUILD_HEADER)),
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

/// Answered before any gate, so a client of any build can read who this daemon is.
fn hello_route(core: &Core, method: &Method, path: &str, now: Instant) -> Option<Route> {
    (method == Method::GET && path == HELLO)
        .then(|| Route::Reply(Reply::json(200, &core.identity(now))))
}

fn gh_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    core.gh()?;
    match (method, path) {
        (&Method::POST, GH_READ) => Some(Route::GhRead),
        (&Method::POST, GH_INVALIDATE) => Some(Route::GhInvalidate),
        _ => None,
    }
}

fn agent_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    (method == Method::POST
        && core.view().is_some()
        && core.sessions().is_some()
        && crate::agent_run::named(path).is_some())
    .then_some(Route::AgentEnsure)
}

/// Ahead of the views, which would answer `/view/chat/<ws>` themselves.
fn chat_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    (core.chat().is_some() && crate::chat_route::is_route(path)).then(|| {
        crate::chat_route::parse(method, path).map_or_else(
            || Route::Reply(Reply::json(404, &json!({ "error": "not found" }))),
            Route::Chat,
        )
    })
}

fn read_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::GET, PR_CONTEXT) if core.context().is_some() => Some(Route::PrContext),
        (&Method::GET, PR_CHECKS) if core.batch().is_some() => Some(Route::PrChecks),
        (&Method::POST, CI_LOGS) if core.ci().is_some() => Some(Route::CiLogs),
        (&Method::POST, WORKLIST) if core.worklist().is_some() => Some(Route::Worklist),
        (&Method::POST, WORKLIST_RESULT) => Some(Route::WorklistResult),
        (&Method::GET, item) if prlist_store::view_kind(item).is_some() => Some(Route::PrListRows),
        (&Method::POST, item) if prlist_store::result_kind(item).is_some() => {
            Some(Route::PrListResult)
        }
        (&Method::GET, item) if top_store::view_path(item).is_some() => Some(Route::TopData),
        (&Method::POST, item) if top_store::result_ws(item).is_some() => Some(Route::TopResult),
        _ => report_route(core, method, path),
    }
}

fn report_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::POST, PERF) if core.perf().is_some() => Some(Route::Perf),
        (&Method::GET, SWEEP) if core.sweep().is_some() => Some(Route::Sweep),
        _ => pane_route(core, method, path),
    }
}

fn pane_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::GET, ANALYTICS) if core.analytics().is_some() => Some(Route::Analytics),
        (&Method::POST, HISTORY) if core.analytics().is_some() => Some(Route::History),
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

fn watch_hint_route(core: &Core, method: &Method, path: &str) -> Option<Route> {
    match (method, path) {
        (&Method::POST, WATCH_EXPIRE) if core.prlist().is_some() => Some(Route::WatchExpire),
        (&Method::POST, WATCH_WAKE) if core.wake().is_some() => Some(Route::WatchWake),
        _ => None,
    }
}

/// The views that read the worktrees: a diff or the local-only work.
fn reads_worktrees(path: &str) -> bool {
    diff_of(path).is_some()
        || crate::diff_panel_run::panel_of(path).is_some()
        || local_of(path).is_some()
        || menu_of(path).is_some()
        || crate::providers_run::providers_of(path).is_some()
        || path == crate::thread_run::PATH
}

fn reads_diff(core: &Core, path: &str) -> bool {
    (core.diffs().is_some() && reads_worktrees(path))
        || ((path == PR_DIFF
            || path == PR_THREADS
            || path.starts_with(crate::finished_diff_run::PREFIX))
            && core.pr_diff().is_some())
        || (path == crate::ticket_run::PATH && core.tickets().is_some())
}

/// Pick the route.
///
/// A caller of another build gets a 409; only a newer one also makes this daemon go, so builds
/// running side by side (a pane that outlived an upgrade, a dev checkout) cannot keep killing each
/// other's daemon.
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
        .or_else(|| chat_route(core, method, path))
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
        (&Method::GET, item) if reads_diff(core, item) => Route::DiffView,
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
        // compared as values: key order depends on whether a sibling crate turns on serde_json's
        // `preserve_order`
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
    fn chat_routes_exist_only_once_the_chat_host_is_set() {
        let item = core("v1", None, false);
        let read = Route::Chat(crate::chat_route::Call {
            ws: "w1".to_owned(),
            verb: crate::chat_route::Verb::Read,
        });
        let unrouted = go(&item, &Method::GET, "/view/chat/w1", &[]);
        assert_ne!(unrouted, read);

        let dir = tempfile::tempdir().unwrap();
        item.set_chat(crate::chat_route::host(
            dir.path(),
            Arc::new(|_token| false),
            Arc::new(|_key| {}),
        ));

        assert_eq!(go(&item, &Method::GET, "/view/chat/w1", &[]), read);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_persons_agent_stop_ends_the_chat_session() {
        use crate::chat_run::tests::{GUARDED, fake};

        let item = Arc::new(core("v1", None, false));
        let chat = fake(GUARDED);
        item.set_chat(crate::chat_route::Host {
            chat: chat.clone(),
            drivers: crate::chat_route::Drivers::default(),
            root: PathBuf::from("."),
            human: Arc::new(|_token| false),
        });
        chat.start("w1", false).await.unwrap();
        let stopper = crate::session_run::agent_stopper(item);

        let _sessionless = tokio::task::spawn_blocking(move || stopper("w1")).await;

        assert!(!chat.running("w1"));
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
        assert_eq!(body["protocol"], 3);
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
