//! `POST /refresh/prlist/<prs|reviews>[?force=1]` answered in obd.
//!
//! The route and `refreshPrList`, whose decisions live in `ob_gh::refresh_prlist`. [`LiveDeps`] is
//! the real `PrListDeps`: one shared GitHub client and rate gate, the root config read on each use,
//! the shared files under the meta dir. The TS server keeps the route as the rollback: obd takes it
//! only once [`install`] has built the service.

use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use num_traits::ToPrimitive as _;
use ob_config::{ROOT_CONFIG_FILE, RootLayers};
use ob_gh::{
    ClientConfig, Clock, ContextReads, FullRead, GhBulk, GhClient, GraphQl, NotifSource,
    NotifVerdict, PrContextStore, PrListCache, PrListDeps, PrListKind, PrListService, Probe,
    RateBudget, RateGate, gate_rows, handle_refresh_prlist, probe_notifs, read_full_rows,
    read_notif_state, read_probe, scan_mentions, system_clock, write_notif_state,
};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use tokio::task::JoinSet;

use crate::analytics_run::AnalyticsHandle;
use crate::batch_run::live;
use crate::ci_run::CiHandle;
use crate::context_run::{ContextHandle, bare_of};
use crate::daemon::Config;
use crate::events::Events;
use crate::files::meta_dir;
use crate::gh_run::{BULK_WINDOW, GhHandle, Links, Settings};
use crate::handler::{Core, Reply};
use crate::keep_run::KeepHandle;
use crate::pane_run::PaneHandle;
use crate::perf_run::PerfHandle;
use crate::pr_diff_run::PrDiffHandle;
use crate::prlist_files::{drop_hints, gate_lookup, take_hints};
use crate::prlist_store::PrListStore;
use crate::schedule_run::ScheduleHandle;
use crate::silence_run::{MentionScan, SilenceHandle};
use crate::sweep_run::SweepHandle;
use crate::ticket_run::TicketHandle;
use crate::top_run::TopHandle;
use crate::view_run::ViewHandle;
use crate::watch_route::WakeHandle;
use crate::webhook_run::github_orgs;
use crate::worklist_run::WorklistHandle;

/// How long the TS server may take to drop its caches for the PRs a notification named.
const INVALIDATE_LIMIT: Duration = Duration::from_millis(800);

/// `watch.reconcile-minutes` when the config has none.
const DEFAULT_RECONCILE_MINUTES: f64 = 5.0;

/// The path prefix of the route.
pub const ROUTE_PREFIX: &str = "/refresh/prlist/";

/// Whether `path` is the route of one of the two lists.
#[must_use]
pub fn is_route(path: &str) -> bool {
    path.strip_prefix(ROUTE_PREFIX)
        .and_then(PrListKind::parse)
        .is_some()
}

/// `?force=1` (the first `force` parameter decides, as `searchParams.get` does).
#[must_use]
pub fn force_of(query: Option<&str>) -> bool {
    query
        .and_then(|queue| {
            queue
                .split('&')
                .find_map(|pred| pred.strip_prefix("force="))
        })
        .is_some_and(|value| value == "1")
}

/// All but the RFC 3986 unreserved characters.
const QUERY_VALUE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

fn encode(text: &str) -> String {
    utf8_percent_encode(text, QUERY_VALUE).to_string()
}

/// Minutes of config in, whole milliseconds out; a negative or huge value is clamped first.
fn minutes_ms(minutes: f64) -> u64 {
    (minutes.clamp(0.0, 1_440.0) * 60_000.0)
        .to_u64()
        .unwrap_or(0)
}

/// The real dependencies of the PR list refresh over a transport `T` (`GhClient`, or a fake in tests).
pub struct LiveDeps<Item> {
    gh: Item,
    gate: Arc<RateGate>,
    clock: Clock,
    root: PathBuf,
    meta: PathBuf,
    lists: PrListStore,
    /// The TS server's socket, for `POST /gh/invalidate`; none leaves its caches alone.
    upstream: Option<PathBuf>,
    login: Mutex<Option<String>>,
}

impl<Item> std::fmt::Debug for LiveDeps<Item> {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("LiveDeps")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl<Item> LiveDeps<Item> {
    #[must_use]
    pub fn new(
        gh: Item,
        gate: Arc<RateGate>,
        clock: Clock,
        root: PathBuf,
        upstream: Option<PathBuf>,
    ) -> Self {
        Self {
            gh,
            gate,
            clock,
            meta: meta_dir(&root),
            root,
            upstream,
            lists: PrListStore::default(),
            login: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn with_lists(mut self, lists: PrListStore) -> Self {
        self.lists = lists;

        self
    }

    fn layers(&self) -> Option<RootLayers> {
        match ob_config::load_root_layers(
            &self.root.join(ROOT_CONFIG_FILE),
            crate::providers::PROVIDERS.vocabulary(),
        ) {
            Ok(line) => Some(line),
            Err(err) => {
                tracing::warn!("prlist: root config not readable: {err}");
                None
            }
        }
    }

    fn setting<Setting>(&self, read: impl FnOnce(&Value) -> Option<Setting>) -> Option<Setting> {
        read(self.layers()?.to_json())
    }

    fn webhooks_on(&self) -> bool {
        self.setting(|jdx| jdx.pointer("/watch/webhooks/enabled")?.as_bool())
            .unwrap_or(false)
    }
}

impl<Item: GraphQl + NotifSource> LiveDeps<Item> {
    /// The mention scan (`silence refresh`) over the shared client and gate: the newest mention of the signed-in user on each of
    /// `urls`. A paused gate refuses unless `forced` and the gate lets one forced call through; a failure feeds the gate.
    ///
    /// # Errors
    /// The pause, the user lookup or the page that failed.
    pub async fn mentions(
        &self,
        urls: &[String],
        forced: bool,
    ) -> Result<std::collections::BTreeMap<String, String>, String> {
        let forced = forced && self.gate.allow_forced();
        if let Some(why) = self.gate.message()
            && !forced
        {
            return Err(why);
        }
        let me = self.login().await?;
        match scan_mentions(&self.gh, urls, &me).await {
            Ok(found) => Ok(found),
            Err(err) => {
                let _seen = self.gate.observe(&err, RateBudget::Unknown);
                Err(err)
            }
        }
    }
}

impl<Item: GraphQl + NotifSource> PrListDeps for LiveDeps<Item> {
    fn orgs(&self) -> Vec<String> {
        self.setting(|jdx| Some(github_orgs(jdx)))
            .unwrap_or_default()
    }

    fn read_cache(&self, kind: PrListKind) -> PrListCache {
        self.lists.get(kind).unwrap_or_default()
    }

    fn write_cache(&self, kind: PrListKind, cache: &PrListCache) {
        self.lists.put(kind, cache.clone());
    }

    fn read_notif(&self) -> ob_gh::NotifState {
        read_notif_state(&self.meta)
    }

    fn write_notif(&self, state: &ob_gh::NotifState) {
        if let Err(err) = write_notif_state(&self.meta, state) {
            tracing::warn!("prlist: could not store the notification state: {err}");
        }
    }

    fn conditional_poll(&self) -> bool {
        self.setting(|jdx| jdx.pointer("/watch/conditionalPoll")?.as_bool())
            .unwrap_or(true)
    }

    fn reconcile_ms(&self) -> u64 {
        minutes_ms(
            self.setting(|jdx| jdx.pointer("/watch/reconcileMinutes")?.as_f64())
                .unwrap_or(DEFAULT_RECONCILE_MINUTES),
        )
    }

    fn hinted(&self, now: u64) -> bool {
        self.webhooks_on() && take_hints(&self.meta, now) > 0
    }

    fn drop_hints(&self) {
        drop_hints(&self.meta);
    }

    async fn login(&self) -> Result<String, String> {
        if let Some(known) = self.login.lock().ok().and_then(|line| line.clone()) {
            return Ok(known);
        }
        let reply = self
            .gh
            .get("/user", &[])
            .await
            .map_err(|err| format!("gh api user failed: {err}"))?;
        let login = serde_json::from_str::<Value>(&reply.body)
            .ok()
            .and_then(|value| value.get("login")?.as_str().map(str::to_owned))
            .filter(|line| reply.status == 200 && !line.is_empty())
            .ok_or_else(|| format!("gh api user failed: HTTP {}", reply.status))?;
        if let Ok(mut known) = self.login.lock() {
            *known = Some(login.clone());
        }
        Ok(login)
    }

    async fn probe(&self, queue: &str, forced: bool) -> Result<Probe, String> {
        read_probe(&self.gh, queue, forced).await
    }

    async fn notifs(
        &self,
        state: &ob_gh::NotifState,
        watched: &std::collections::BTreeSet<String>,
        now: u64,
    ) -> NotifVerdict {
        probe_notifs(&self.gh, state, watched, now).await
    }

    async fn read_full(&self, req: &FullRead<'_>) -> Result<Vec<Value>, String> {
        read_full_rows(crate::providers::BOTS, &self.gh, req)
            .await
            .map_err(String::from)
    }

    fn with_gates(&self, cache: PrListCache) -> PrListCache {
        let Some(layers) = self.layers() else {
            return cache;
        };
        let gate_of = gate_lookup(&layers, &self.root);
        PrListCache {
            rows: gate_rows(&cache.rows, gate_of),
            ..cache
        }
    }

    async fn invalidate_named(&self, rows: &[Value], keys: &[String]) {
        let Some(sock) = self.upstream.clone() else {
            return;
        };
        let mut by_repo: Vec<(String, Vec<u64>)> = Vec::new();
        for key in keys {
            let found = rows.iter().find_map(|result| {
                let repo = result.get("repo")?.as_str()?;
                let number = result.get("number")?.as_u64()?;
                (format!("{}#{number}", repo.to_lowercase()) == *key)
                    .then(|| (repo.to_owned(), number))
            });
            let Some((repo, number)) = found else {
                continue;
            };
            match by_repo.iter_mut().find(|(result, _)| *result == repo) {
                Some((_, numbers)) => numbers.push(number),
                None => by_repo.push((repo, vec![number])),
            }
        }
        let mut calls = JoinSet::new();
        for (repo, numbers) in by_repo {
            let numbers: Vec<String> = numbers.iter().map(ToString::to_string).collect();
            let target = format!(
                "/gh/invalidate?repo={}&numbers={}",
                encode(&repo),
                numbers.join(",")
            );
            let sock = sock.clone();
            calls.spawn(async move {
                // best effort: the full read that follows is only a little staler when this fails
                let _sent = crate::upstream::post(&sock, &target, INVALIDATE_LIMIT)
                    .await
                    .is_ok();
            });
        }
        while calls.join_next().await.is_some() {}
    }

    fn report(&self, what: &str, why: &str) {
        tracing::warn!(what, "prlist: {why}");
    }

    fn paused(&self) -> Option<String> {
        self.gate.message()
    }

    fn allow_forced(&self) -> bool {
        self.gate.allow_forced()
    }

    fn observe(&self, text: &str) {
        let _seen = self.gate.observe(text, RateBudget::Unknown);
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }
}

type Reading = Pin<Box<dyn Future<Output = Option<(u16, Value)>> + Send>>;

/// The route's service with its dependencies erased, so `Core` holds one type.
#[derive(Clone)]
pub struct PrListHandle(
    Arc<dyn Fn(String, bool) -> Reading + Send + Sync>,
    Arc<dyn Fn(PrListKind) + Send + Sync>,
    Option<MentionScan>,
);

impl std::fmt::Debug for PrListHandle {
    fn fmt(&self, file: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        file.debug_struct("PrListHandle").finish_non_exhaustive()
    }
}

impl PrListHandle {
    #[must_use]
    pub fn new<Data: PrListDeps>(service: PrListService<Data>) -> Self {
        let expiring = service.clone();

        Self(
            Arc::new(move |path, force| {
                let service = service.clone();
                Box::pin(async move { handle_refresh_prlist(&service, &path, force).await })
            }),
            Arc::new(move |kind| expiring.expire(kind)),
            None,
        )
    }

    /// Scan for new mentions after a refresh of the @prs list.
    #[must_use]
    pub(crate) fn scanning(mut self, scan: MentionScan) -> Self {
        self.2 = Some(scan);

        self
    }

    /// Count the PR list `kind` as old (a webhook said it changed).
    pub fn expire(&self, kind: PrListKind) {
        (self.1)(kind);
    }
}

/// Answer one `POST /refresh/prlist/<kind>`.
///
/// A list read now (`served: "fresh"`) tells the panes to read it again, with the keys the TS
/// server publishes: `prlist:<kind>` and `prs:<kind>`. A hit, a stale value and a joined read
/// publish nothing.
pub async fn answer(
    handle: &PrListHandle,
    events: &Events,
    path: &str,
    force: bool,
) -> Option<Reply> {
    let (status, body) = (handle.0)(path.to_owned(), force).await?;
    let fresh = status == 200 && body.get("served").and_then(Value::as_str) == Some("fresh");
    let kind = path.strip_prefix(ROUTE_PREFIX).and_then(PrListKind::parse);
    if let Some(kind) = kind.filter(|_| fresh) {
        crate::prlist_store::publish(events, kind);
    }
    if let (Some(PrListKind::Prs), Some(scan)) = (kind, &handle.2) {
        scan.kick();
    }
    Some(Reply::json(status, &body))
}

/// Build the service and give it to the daemon: obd fronts the TS server. A token that cannot be
/// read leaves the route with the TS server.
pub async fn install(cfg: Config, core: Arc<Core>) {
    // needs no upstream and no gh: a missing token or TS server must not leave `POST /refresh/perf` a 404
    let analytics = AnalyticsHandle::new(&cfg.root);
    let perf = PerfHandle::new(&cfg.root).reading(analytics.clone());
    core.set_perf(perf.holding(core.tops().clone()));
    // the views read files and run `ob`, so they need neither an upstream nor gh: a GUI reads them with both absent
    let view = ViewHandle::new(&cfg.root).reading(Arc::clone(core.machine()));
    core.set_view(view.querying(analytics.clone()));
    core.set_pane(PaneHandle::new(&cfg.root, &crate::export_run::ob_program()));
    // a tracker's own program reads without a forge, so the reader's route waits for no client
    core.set_tickets(TicketHandle::new(cfg.root.clone()));
    // the sweep, the keepers and the wake run children of `ob` and need no gh token: a missing one must not stop them
    core.set_analytics(analytics);
    core.set_sweep(SweepHandle::live(&cfg.root));
    core.set_keep(KeepHandle::live(&cfg.root, Arc::clone(core.machine())));
    core.set_schedules(ScheduleHandle::live(&cfg.root));
    core.set_wake(WakeHandle::new(&cfg.root));
    // the TS server's socket, told about invalidations; with none, nothing is told
    let up = core.upstream().map(|unit| unit.sock().to_path_buf());
    core.worklist_stores().serve_from(&meta_dir(&cfg.root));
    let marker = meta_dir(&cfg.root).join(ob_meter::gh::LIMIT_FILE);
    let gate = Arc::new(RateGate::new(system_clock()).with_marker(marker));
    let gh = match GhClient::connect(ClientConfig::default(), Arc::clone(&gate)).await {
        Ok(gh) => gh,
        Err(err) => {
            tracing::warn!("prlist: not served by obd, the TS server keeps it: {err}");
            return;
        }
    };
    let settings = Settings::load(&cfg.root);
    let bulk = {
        let gate = Arc::clone(&gate);
        move |transport: GhClient| {
            GhBulk::new(
                transport,
                Arc::clone(&gate),
                system_clock(),
                settings.policy,
                BULK_WINDOW,
            )
        }
    };
    let reads = ContextReads::new(
        bulk(gh.for_caller("pr context")),
        &meta_dir(&cfg.root),
        {
            let root = cfg.root.clone();
            Box::new(move |slug: &str| bare_of(&root, slug))
        },
        Some(Arc::clone(&gate)),
        (crate::providers::CI.runs, crate::providers::BOTS),
    );
    let context = ContextHandle::new(PrContextStore::new(reads));
    core.set_context(context.clone());
    let batch = live(
        Arc::new(gh.for_caller("pr batch")),
        Arc::clone(&gate),
        &cfg.root,
    );
    core.set_batch(batch.clone());
    core.set_pr_diff(PrDiffHandle::new(
        gh.for_caller("pr diff"),
        cfg.root.clone(),
    ));
    core.set_top(TopHandle::live(
        &cfg.root,
        Arc::clone(&gate),
        core.tops().clone(),
    ));
    core.set_worklist(WorklistHandle::new(&cfg.root, Arc::clone(&gate)));
    core.set_ci(CiHandle::new(meta_dir(&cfg.root), Arc::clone(&gate)));
    core.set_rest(gh.for_caller("ci jobs"));
    core.set_gh(GhHandle::new(
        bulk(gh.for_caller("gh reads")),
        {
            let gh = gh.for_caller("gh reads");
            move || bulk(gh.clone())
        },
        settings,
        Links {
            root: cfg.root.clone(),
            upstream: up.clone(),
            also: Arc::new(move |repo, numbers| {
                batch.forget(repo);
                context.invalidate(repo, numbers)
            }),
        },
    ));
    let lists = core.prlists().clone();
    let log = ob_automation::root_log(&cfg.root, &meta_dir(&cfg.root));
    let root = cfg.root.clone();
    let deps = LiveDeps::new(
        gh.for_caller("pr lists"),
        gate,
        system_clock(),
        cfg.root,
        up,
    )
    .with_lists(lists);
    let service = PrListService::new(deps);
    core.set_silence(SilenceHandle::new(service.clone(), log));
    let scan = MentionScan::new(&root, crate::export_run::ob_program());
    core.set_prlist(PrListHandle::new(service).scanning(scan));
    tracing::info!("prlist: refreshes and the mention scan answered by obd");
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::version::BuildId;

    #[test]
    fn a_query_value_keeps_only_unreserved_characters() {
        assert_eq!(
            encode("o/r-_.~!*'() é"),
            "o%2Fr-_.~%21%2A%27%28%29%20%C3%A9"
        );
    }

    #[tokio::test]
    async fn perf_views_sweep_keep_and_wake_are_served_when_there_is_no_upstream_to_front() {
        let dir = tempfile::tempdir().expect("tempdir");
        let id = BuildId {
            version: "v1".to_owned(),
            build_time: None,
        };
        let cfg = Config {
            root: dir.path().to_path_buf(),
            stem: "server".to_owned(),
            id: id.clone(),
            pid: 1,
            uid: 1,
            runtime_dir: dir.path().to_path_buf(),
            upstream: None,
            worker_file: None,
            passes: Vec::new(),
            watch: None,
        };
        let core = Arc::new(Core::new(id, 1, Instant::now(), None));

        install(cfg, Arc::clone(&core)).await;

        assert_eq!(
            (
                core.perf().is_some(),
                core.view().is_some(),
                core.sweep().is_some(),
                core.keep().is_some(),
                core.schedules().is_some(),
                core.wake().is_some(),
                core.analytics().is_some(),
                core.pane().is_some(),
                core.tickets().is_some(),
            ),
            (true, true, true, true, true, true, true, true, true)
        );
    }
}
