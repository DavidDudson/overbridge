//! `POST /refresh/prlist/<prs|reviews>[?force=1]` answered in obd (port of the route in `src/server.ts` and `refreshPrList` in
//! `src/prlist-refresh.ts`, whose decisions live in `ob_gh::refresh_prlist`). [`LiveDeps`] is the real `PrListDeps`: one shared
//! GitHub client and rate gate, the root config read on each use (as `loadRootLayers` is), the shared files under the meta dir.
//! The TS server keeps the route as the rollback: obd takes it only once [`install`] has built the service.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ob_config::{ROOT_CONFIG_FILE, RootLayers};
use ob_gh::{
    ClientConfig, Clock, FullRead, GhClient, GraphQl, NotifSource, NotifVerdict, PrListCache,
    PrListDeps, PrListKind, PrListService, Probe, RateBudget, RateGate, gate_rows,
    handle_refresh_prlist, probe_notifs, read_full_rows, read_notif_state, read_prlist, read_probe,
    scan_mentions, system_clock, write_notif_state, write_prlist,
};
use serde_json::Value;
use tokio::task::JoinSet;

use crate::daemon::Config;
use crate::events::Events;
use crate::files::meta_dir;
use crate::handler::{Core, Reply};
use crate::prlist_files::{drop_hints, gate_lookup, take_hints};
use crate::silence_run::SilenceHandle;
use crate::webhook_run::{github_orgs, server_on};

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
        .and_then(|q| q.split('&').find_map(|p| p.strip_prefix("force=")))
        .is_some_and(|v| v == "1")
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "minutes of config in, whole milliseconds out; a negative or huge value is clamped first"
)]
fn minutes_ms(minutes: f64) -> u64 {
    (minutes.clamp(0.0, 1_440.0) * 60_000.0) as u64
}

/// The real dependencies of the PR list refresh over a transport `T` (`GhClient`, or a fake in tests).
pub struct LiveDeps<T> {
    gh: T,
    gate: Arc<RateGate>,
    clock: Clock,
    root: PathBuf,
    meta: PathBuf,
    /// The TS server's socket, for `POST /gh/invalidate`; none leaves its caches alone.
    upstream: Option<PathBuf>,
    login: Mutex<Option<String>>,
}

impl<T> std::fmt::Debug for LiveDeps<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveDeps")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl<T> LiveDeps<T> {
    #[must_use]
    pub fn new(
        gh: T,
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
            login: Mutex::new(None),
        }
    }

    fn layers(&self) -> Option<RootLayers> {
        match ob_config::load_root_layers(&self.root.join(ROOT_CONFIG_FILE)) {
            Ok(l) => Some(l),
            Err(e) => {
                tracing::warn!("prlist: root config not readable: {e}");
                None
            }
        }
    }

    fn setting<R>(&self, read: impl FnOnce(&Value) -> Option<R>) -> Option<R> {
        read(self.layers()?.to_json())
    }

    fn webhooks_on(&self) -> bool {
        self.setting(|j| j.pointer("/watch/webhooks/enabled")?.as_bool())
            .unwrap_or(false)
    }
}

impl<T: GraphQl + NotifSource> LiveDeps<T> {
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
            Err(e) => {
                let _seen = self.gate.observe(&e, RateBudget::Unknown);
                Err(e)
            }
        }
    }
}

impl<T: GraphQl + NotifSource> PrListDeps for LiveDeps<T> {
    fn orgs(&self) -> Vec<String> {
        self.setting(|j| Some(github_orgs(j))).unwrap_or_default()
    }

    fn read_cache(&self, kind: PrListKind) -> PrListCache {
        read_prlist(&self.meta, kind)
    }

    fn write_cache(&self, kind: PrListKind, cache: &PrListCache) {
        if let Err(e) = write_prlist(&self.meta, kind, cache) {
            tracing::warn!("prlist: could not store the {} list: {e}", kind.name());
        }
    }

    fn read_notif(&self) -> ob_gh::NotifState {
        read_notif_state(&self.meta)
    }

    fn write_notif(&self, state: &ob_gh::NotifState) {
        if let Err(e) = write_notif_state(&self.meta, state) {
            tracing::warn!("prlist: could not store the notification state: {e}");
        }
    }

    fn conditional_poll(&self) -> bool {
        self.setting(|j| j.pointer("/watch/conditionalPoll")?.as_bool())
            .unwrap_or(true)
    }

    fn reconcile_ms(&self) -> u64 {
        minutes_ms(
            self.setting(|j| j.pointer("/watch/reconcileMinutes")?.as_f64())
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
        if let Some(known) = self.login.lock().ok().and_then(|l| l.clone()) {
            return Ok(known);
        }
        let reply = self
            .gh
            .get("/user", &[])
            .await
            .map_err(|e| format!("gh api user failed: {e}"))?;
        let login = serde_json::from_str::<Value>(&reply.body)
            .ok()
            .and_then(|v| v.get("login")?.as_str().map(str::to_owned))
            .filter(|l| reply.status == 200 && !l.is_empty())
            .ok_or_else(|| format!("gh api user failed: HTTP {}", reply.status))?;
        if let Ok(mut known) = self.login.lock() {
            *known = Some(login.clone());
        }
        Ok(login)
    }

    async fn probe(&self, q: &str, forced: bool) -> Result<Probe, String> {
        read_probe(&self.gh, q, forced).await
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
        read_full_rows(&self.gh, req).await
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
            let found = rows.iter().find_map(|r| {
                let repo = r.get("repo")?.as_str()?;
                let number = r.get("number")?.as_u64()?;
                (format!("{}#{number}", repo.to_lowercase()) == *key)
                    .then(|| (repo.to_owned(), number))
            });
            let Some((repo, number)) = found else {
                continue;
            };
            match by_repo.iter_mut().find(|(r, _)| *r == repo) {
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
pub struct PrListHandle(Arc<dyn Fn(String, bool) -> Reading + Send + Sync>);

impl std::fmt::Debug for PrListHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrListHandle").finish_non_exhaustive()
    }
}

impl PrListHandle {
    pub fn new<D: PrListDeps>(service: PrListService<D>) -> Self {
        Self(Arc::new(move |path, force| {
            let service = service.clone();
            Box::pin(async move { handle_refresh_prlist(&service, &path, force).await })
        }))
    }
}

/// Answer one `POST /refresh/prlist/<kind>`. A list read now (`served: "fresh"`) tells the panes to read it again, with the keys
/// the TS server publishes: `prlist:<kind>` and `prs:<kind>`. A hit, a stale value and a joined read publish nothing.
pub async fn answer(
    handle: &PrListHandle,
    events: &Events,
    path: &str,
    force: bool,
) -> Option<Reply> {
    let (status, body) = (handle.0)(path.to_owned(), force).await?;
    let fresh = status == 200 && body.get("served").and_then(Value::as_str) == Some("fresh");
    if let Some(kind) = path
        .strip_prefix(ROUTE_PREFIX)
        .and_then(PrListKind::parse)
        .filter(|_| fresh)
    {
        events.publish(&format!("prlist:{}", kind.name()));
        events.publish(&format!("prs:{}", kind.name()));
    }
    Some(Reply::json(status, &body))
}

/// Build the service and give it to the daemon: obd fronts the TS server and `rust.server` is `on`. Anything else (or a token
/// that cannot be read) leaves the route with the TS server, which is the rollback.
pub async fn install(cfg: Config, core: Arc<Core>) {
    let Some(up) = core.upstream.as_ref().map(|u| u.sock.clone()) else {
        return;
    };
    let file = cfg.root.join(ROOT_CONFIG_FILE);
    let on = ob_config::load_root_layers(&file).is_ok_and(|l| server_on(l.to_json()));
    if !on {
        return;
    }
    let gate = Arc::new(RateGate::new(system_clock()));
    let gh = match GhClient::connect(ClientConfig::default(), Arc::clone(&gate)).await {
        Ok(gh) => gh,
        Err(e) => {
            tracing::warn!("prlist: not served by obd, the TS server keeps it: {e}");
            return;
        }
    };
    let deps = LiveDeps::new(gh, gate, system_clock(), cfg.root, Some(up));
    let service = PrListService::new(deps);
    core.set_silence(SilenceHandle::new(service.clone()));
    core.set_prlist(PrListHandle::new(service));
    tracing::info!("prlist: refreshes and the mention scan answered by obd");
}
