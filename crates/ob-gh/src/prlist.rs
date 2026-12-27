//! Refreshing the two PR lists, and the `/refresh/prlist/*` route.
//!
//! [`refresh_prlist`] probes each list (one GraphQL point) and reads it in full only when the probe changed,
//! the rows are old, the last read failed, or `force` (the user's `r`). For `prs`, a conditional `GET
//! /notifications` (a 304 costs no points) comes first: while it is quiet and a real probe ran within
//! `watch.reconcile-minutes`, the cached rows stand unprobed. A notification for a listed PR invalidates the
//! server's caches for it and forces the full read; an unclear answer runs the probe. Pure over
//! [`PrListDeps`] (no network or disk in tests). [`PrListService`] is the route: single flight per list, a
//! TTL, and a back-off after a failure.

use std::collections::HashSet;
use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use ob_prlist::Listed;

use crate::notif::{NotifAnswer, NotifState, NotifVerdict, WatchKeys, is_quiet};
use crate::probe::{
    MAX_PAGE_SIZE, Probe, REVIEW_PAGE_SIZE, combined_signature, page_size_for,
    review_search_string, search_query,
};

/// A full read this often even with an unchanged probe, which cannot see a check inside a pending rollup or a
/// bot's comment count.
pub(crate) const FULL_MAX_AGE_MS: u64 = 10 * 60_000;

/// After a failed notifications call, how long the probe runs alone.
pub(crate) const NOTIF_RETRY_MS: u64 = 10 * 60_000;

/// A list read this recently is served as it is.
pub(crate) const PRLIST_TTL_MS: u64 = 30_000;

const BACKOFF_BASE_MS: u64 = 15_000;
const BACKOFF_MAX_MS: u64 = 5 * 60_000;

/// The two PR lists in the orchestration tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PrListKind {
    /// PRs you opened.
    Prs,
    /// PRs waiting for your review.
    Reviews,
}

impl PrListKind {
    /// The name used in the route and the file.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Prs => "prs",
            Self::Reviews => "reviews",
        }
    }

    /// The kind a route names.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "prs" => Some(Self::Prs),
            "reviews" => Some(Self::Reviews),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrListCache {
    /// When the cache was last refreshed (read or confirmed).
    #[serde(default)]
    pub at: u64,
    /// The rows, as the pane reads them. Opaque here: the full read builds them.
    #[serde(default)]
    pub rows: Vec<Value>,
    /// Why the last read failed, if it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The probe the rows were read after: a refresh whose probe matches it keeps the rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// When the rows were last read in full.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_at: Option<u64>,
    /// Who `gh` is signed in as, for the reviews list: the login its read searched for, kept for a pane that must not ask `gh`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login: Option<String>,
}

/// Whether a refresh may keep the cached rows: the probe matches what they were read after, and they are young and whole.
#[must_use]
pub fn keep_rows(old: &PrListCache, signature: &str, now: u64) -> bool {
    old.signature.as_deref() == Some(signature) && is_current(old, now)
}

/// The last read succeeded, and the last read of every row is young enough to build on.
fn is_current(old: &PrListCache, now: u64) -> bool {
    old.error.is_none()
        && old.full_at.is_some_and(|at| {
            now < at.saturating_add(FULL_MAX_AGE_MS) && at <= now.saturating_add(FULL_MAX_AGE_MS)
        })
}

/// What one full read is asked.
#[derive(Debug)]
pub struct FullRead<'a> {
    /// Which list.
    pub kind: PrListKind,
    /// The owners searched (none: every owner).
    pub orgs: &'a [String],
    /// The page size of each search, in `orgs` order.
    pub page_sizes: &'a [usize],
    /// Your login (the reviews list).
    pub login: Option<&'a str>,
    /// The rows held now, so the read can carry what the user already saw.
    pub old_rows: &'a [Value],
    /// The PRs the probe listed (the reviews list).
    pub listed: &'a [Listed],
    /// The signature `old_rows` were read under, to read only what moved since; none reads every row.
    pub signature: Option<&'a str>,
    /// Now, ms since the epoch.
    pub now: u64,
    /// The user's own refresh.
    pub forced: bool,
}

/// What a refresh reads and writes, injected.
pub trait PrListDeps: Send + Sync + 'static {
    /// `github-orgs` of the root config.
    fn orgs(&self) -> Vec<String>;
    /// The stored list.
    fn read_cache(&self, kind: PrListKind) -> PrListCache;
    /// Store a list.
    fn write_cache(&self, kind: PrListKind, cache: &PrListCache);
    /// The notification probe's state.
    fn read_notif(&self) -> NotifState;
    /// Store the notification probe's state.
    fn write_notif(&self, state: &NotifState);
    /// `watch.conditional-poll`.
    fn conditional_poll(&self) -> bool;
    /// `watch.reconcile-minutes` in ms.
    fn reconcile_ms(&self) -> u64;
    /// Whether webhook deliveries arrived since the last read (and takes them).
    fn hinted(&self, now: u64) -> bool;
    /// Forget the deliveries.
    fn drop_hints(&self);
    /// Your GitHub login.
    fn login(&self) -> impl Future<Output = Result<String, String>> + Send;
    /// One probe of search string `q`.
    fn probe(
        &self,
        query: &str,
        forced: bool,
    ) -> impl Future<Output = Result<Probe, String>> + Send;
    /// The notification feed's verdict.
    fn notifs(
        &self,
        state: &NotifState,
        watched: &BTreeSet<String>,
        now: u64,
    ) -> impl Future<Output = NotifVerdict> + Send;
    /// Read the list in full: the rows, with what was already seen carried over.
    fn read_full(
        &self,
        req: &FullRead<'_>,
    ) -> impl Future<Output = Result<Vec<Value>, String>> + Send;
    /// The rows with the CI gates of the root config applied.
    fn with_gates(&self, cache: PrListCache) -> PrListCache;
    /// Drop what the server holds for the PRs the feed named, so the full read that follows is not served from its caches.
    fn invalidate_named(&self, rows: &[Value], keys: &[String]) -> impl Future<Output = ()> + Send;
    /// An error worth a report (it never fails the refresh).
    fn report(&self, what: &str, why: &str);
    /// Why GitHub may not be called (the rate-limit gate), if it may not.
    fn paused(&self) -> Option<String>;
    /// Whether a forced refresh goes past a pause (once).
    fn allow_forced(&self) -> bool;
    /// A failure text that reads as a rate limit feeds the gate.
    fn observe(&self, text: &str);
    /// Milliseconds since the epoch.
    fn now(&self) -> u64;
}

fn review_orgs(orgs: &[String]) -> Vec<Option<&str>> {
    if orgs.is_empty() {
        vec![None]
    } else {
        orgs.iter().map(|org| Some(org.as_str())).collect()
    }
}

async fn probe_list<Deps: PrListDeps>(
    deps: &Deps,
    kind: PrListKind,
    orgs: &[String],
    login: Option<&str>,
    forced: bool,
) -> Result<Vec<Probe>, String> {
    let queries: Vec<String> = match kind {
        PrListKind::Prs => vec![search_query(orgs)],
        PrListKind::Reviews => review_orgs(orgs)
            .into_iter()
            .map(|owner| review_search_string(login.unwrap_or(""), owner))
            .collect(),
    };
    let mut probes = Vec::with_capacity(queries.len());
    for query in &queries {
        probes.push(deps.probe(query, forced).await?);
    }
    Ok(probes)
}

fn url_of(row: &Value) -> &str {
    row.get("url").and_then(Value::as_str).unwrap_or("")
}

/// The notification feed's verdict on the open PRs in `rows`. None (run the probe) when it cannot say: off,
/// backing off, a failed call, or PRs it cannot match, as on a GitHub Enterprise host.
async fn notif_verdict<Deps: PrListDeps>(
    deps: &Deps,
    rows: &[Value],
    state: &NotifState,
    now: u64,
) -> Option<NotifAnswer> {
    let open: Vec<&Value> = rows
        .iter()
        .filter(|node| !node.get("merged").and_then(Value::as_bool).unwrap_or(false))
        .collect();
    let watched: BTreeSet<String> = open
        .iter()
        .map(|row| url_of(row))
        .collect::<WatchKeys>()
        .into();
    let off = !deps.conditional_poll();
    let unmatched = watched.len() < open.len();
    if off || open.is_empty() || unmatched || now < state.retry_at {
        return None;
    }
    match deps.notifs(state, &watched, now).await {
        NotifVerdict::Answer(arg) => Some(arg),
        NotifVerdict::Unusable(why) => {
            deps.write_notif(&NotifState {
                retry_at: now.saturating_add(NOTIF_RETRY_MS),
                ..state.clone()
            });
            deps.report(
                "notifications probe",
                &format!("notifications probe unusable: {why}"),
            );
            None
        }
    }
}

enum Outcome {
    /// The feed is quiet: the rows stand.
    Quiet(PrListCache),
    /// The probe decided: kept or read in full.
    Done(PrListCache),
}

struct Attempt<'a> {
    kind: PrListKind,
    orgs: &'a [String],
    old: &'a PrListCache,
    state: &'a NotifState,
    now: u64,
    force: bool,
}

/// Whether this read may ask the notifications feed whether anything changed.
fn asks_notifications(attempt: &Attempt<'_>, hinted: bool) -> bool {
    attempt.kind == PrListKind::Prs
        && !attempt.force
        && !hinted
        && attempt.old.error.is_none()
        && attempt.old.full_at.is_some()
}

/// The quiet outcome, when the feed says nothing changed and the last full read is recent enough.
fn quiet_outcome<Deps: PrListDeps>(
    deps: &Deps,
    attempt: &Attempt<'_>,
    notif: Option<&NotifAnswer>,
) -> Option<Outcome> {
    let number = notif?;
    let Attempt {
        old, state, now, ..
    } = *attempt;
    let recent = old
        .full_at
        .is_some_and(|at| now < at.saturating_add(FULL_MAX_AGE_MS));
    if !is_quiet(number, state, now, deps.reconcile_ms()) || !recent {
        return None;
    }
    deps.write_notif(number.state());
    Some(Outcome::Quiet(PrListCache {
        at: now,
        ..old.clone()
    }))
}

/// The most rows one full read of a list asks for in one search.
fn listed_cap(kind: PrListKind) -> usize {
    if kind == PrListKind::Reviews {
        REVIEW_PAGE_SIZE
    } else {
        MAX_PAGE_SIZE
    }
}

/// The probe lines whose rows may be reused: a notification is news a line may not carry, so the PRs it names lose
/// theirs. None when it names none: any PR may have changed.
fn unnamed_lines(signature: &str, rows: &[Value], notif: Option<&NotifAnswer>) -> Option<String> {
    let Some(NotifAnswer::Changed { prs, .. }) = notif else {
        return Some(signature.to_owned());
    };
    let named: HashSet<&str> = rows
        .iter()
        .filter(|row| {
            let repo = row.get("repo").and_then(Value::as_str).unwrap_or("");
            let number = row.get("number").and_then(Value::as_u64).unwrap_or(0);
            prs.contains(&format!("{}#{number}", repo.to_lowercase()))
        })
        .filter_map(|row| row.get("url")?.as_str())
        .collect();
    let lines: Vec<&str> = signature
        .lines()
        .filter(|line| !named.contains(line.split(' ').next().unwrap_or("")))
        .collect();

    (!prs.is_empty()).then(|| lines.join("\n"))
}

fn page_sizes_of(kind: PrListKind, probes: &[Probe]) -> Vec<usize> {
    let cap = listed_cap(kind);
    probes
        .iter()
        .map(|part| cap.min(page_size_for(part.count)))
        .collect()
}

async fn attempt<Deps: PrListDeps>(
    deps: &Deps,
    attempt: &Attempt<'_>,
    notif: &mut Option<NotifAnswer>,
) -> Result<Outcome, String> {
    let Attempt {
        kind,
        orgs,
        old,
        state,
        now,
        force,
    } = *attempt;
    let login = if kind == PrListKind::Reviews {
        Some(deps.login().await?)
    } else {
        None
    };
    // webhook deliveries the server received since the last read: each is a change, whatever the feed says
    let hinted = kind == PrListKind::Prs && deps.hinted(now);
    if asks_notifications(attempt, hinted) {
        *notif = notif_verdict(deps, &old.rows, state, now).await;
    }
    if let Some(outcome) = quiet_outcome(deps, attempt, notif.as_ref()) {
        return Ok(outcome);
    }
    if let Some(NotifAnswer::Changed { prs, .. }) = notif.as_ref() {
        deps.invalidate_named(&old.rows, prs).await;
    }
    let probes = probe_list(deps, kind, orgs, login.as_deref(), force).await?;
    let signature = combined_signature(&probes);
    let changed = matches!(notif, Some(NotifAnswer::Changed { .. }));
    if !force && !hinted && !changed && keep_rows(old, &signature, now) {
        return Ok(Outcome::Done(PrListCache {
            at: now,
            login: login.or_else(|| old.login.clone()),
            ..old.clone()
        }));
    }
    let page_sizes = page_sizes_of(kind, &probes);
    let listed: Vec<Listed> = probes
        .iter()
        .flat_map(|probe| probe.found.iter().take(listed_cap(kind)).cloned())
        .collect();
    let held = old
        .signature
        .as_deref()
        // a webhook delivery names no PR, so it reads every row
        .filter(|_| !hinted && !force && is_current(old, now) && old.login == login)
        .and_then(|signature| unnamed_lines(signature, &old.rows, notif.as_ref()));
    let rows = deps
        .read_full(&FullRead {
            kind,
            orgs,
            page_sizes: &page_sizes,
            login: login.as_deref(),
            old_rows: &old.rows,
            listed: &listed,
            signature: held.as_deref(),
            now,
            forced: force,
        })
        .await?;
    Ok(Outcome::Done(PrListCache {
        at: now,
        rows,
        error: None,
        signature: Some(signature),
        // a partial read keeps the age of the last whole one, so every row is read again in time
        full_at: held.and(old.full_at).or(Some(now)),
        login,
    }))
}

/// Refresh one list: probe it, and read it in full only when needed. A failed read keeps the old rows and records the
/// error, so the next refresh reads in full.
pub async fn refresh_prlist<Deps: PrListDeps>(
    deps: &Deps,
    kind: PrListKind,
    now: u64,
    force: bool,
) -> PrListCache {
    let orgs = deps.orgs();
    let old = deps.read_cache(kind);
    let state = deps.read_notif();
    let mut notif: Option<NotifAnswer> = None;
    let run = Attempt {
        kind,
        orgs: &orgs,
        old: &old,
        state: &state,
        now,
        force,
    };
    let mut cache = match attempt(deps, &run, &mut notif).await {
        Ok(Outcome::Quiet(check)) => {
            let check = deps.with_gates(check);
            deps.write_cache(kind, &check);
            return check;
        }
        Ok(Outcome::Done(check)) => check,
        Err(err) => PrListCache {
            at: now,
            error: Some(err),
            ..old.clone()
        },
    };
    cache = deps.with_gates(cache);
    deps.write_cache(kind, &cache);
    // after the read, so a failed or killed one leaves the notification unhandled and the next refresh sees it again
    if kind == PrListKind::Prs && cache.error.is_none() {
        let base = notif.map_or_else(|| deps.read_notif(), |number| number.state().clone());
        deps.write_notif(&NotifState {
            real_at: now,
            ..base
        });
        deps.drop_hints();
    }
    cache
}

/// How a refresh was served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    /// Within the TTL.
    Hit,
    /// The last value, after a failure.
    Stale,
    /// Read now.
    Fresh,
    /// Joined a read already out.
    Shared,
}

impl Served {
    /// The text in the reply.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Stale => "stale",
            Self::Fresh => "fresh",
            Self::Shared => "shared",
        }
    }
}

type Flighted = Option<Result<u64, String>>;

/// How one refresh starts: the list, whether the user forced it, and when it began.
struct Launch {
    kind: PrListKind,
    force: bool,
    now: u64,
}

struct Flight {
    id: u64,
    rx: watch::Receiver<Flighted>,
    /// A forced read waiting behind an earlier read: forced callers join it until it starts.
    queued_forced: Arc<AtomicBool>,
}

#[derive(Default)]
struct Entry {
    value: Option<u64>,
    at_ms: Option<u64>,
    failures: u32,
    retry_at: u64,
    error: Option<String>,
    flight: Option<Flight>,
}

#[derive(Default)]
struct State {
    entries: HashMap<&'static str, Entry>,
    next_flight: u64,
}

struct Inner<Deps> {
    deps: Deps,
    state: Mutex<State>,
}

/// The `/refresh/prlist/*` route: single flight per list, a TTL, and a back-off after a failure.
pub struct PrListService<Deps> {
    inner: Arc<Inner<Deps>>,
}

impl<Deps> Clone for PrListService<Deps> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<Deps> std::fmt::Debug for PrListService<Deps> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("PrListService").finish_non_exhaustive()
    }
}

impl<Deps: PrListDeps> PrListService<Deps> {
    /// A service over `deps`.
    pub fn new(deps: Deps) -> Self {
        Self {
            inner: Arc::new(Inner {
                deps,
                state: Mutex::new(State::default()),
            }),
        }
    }

    /// Count `kind` as old, so the next refresh reads it again while a failure still serves the last value (a webhook said it changed).
    pub fn expire(&self, kind: PrListKind) {
        if let Some(entry) = self.lock().entries.get_mut(kind.name()) {
            entry.at_ms = None;
        }
    }

    /// The dependencies the service reads through, for a route that shares them (the mention scan).
    #[must_use]
    pub fn deps(&self) -> &Deps {
        &self.inner.deps
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// A forced read goes past a pause once, a failed read feeds the gate, and the reply is when the list was
    /// read.
    async fn run(&self, kind: PrListKind, force: bool) -> Result<u64, String> {
        let deps = &self.inner.deps;
        let forced = force && deps.allow_forced();
        if let Some(why) = deps.paused()
            && !forced
        {
            return Err(why);
        }
        let read = refresh_prlist(deps, kind, deps.now(), forced).await;
        if let Some(err) = read.error {
            deps.observe(&err);
            return Err(err);
        }
        Ok(read.at)
    }

    /// Refresh `kind`; `force` (the user's) reads after any read already out. Resolves how it was served, and
    /// the failure that left a stale value.
    ///
    /// # Errors
    /// The failure, when there is no value to serve instead.
    pub async fn refresh(
        &self,
        kind: PrListKind,
        force: bool,
    ) -> Result<(Served, Option<String>), String> {
        let name = kind.name();
        let now = self.inner.deps.now();
        let (mut rx, served) = {
            let mut state = self.lock();
            let err = state.entries.entry(name).or_default();
            let cached = err.value.is_some();
            let age = err.at_ms.map_or(u64::MAX, |text| now.saturating_sub(text));
            let join = err
                .flight
                .as_ref()
                .filter(|field| !force || field.queued_forced.load(Ordering::SeqCst))
                .map(|field| field.rx.clone());
            let started = if let Some(rx) = join {
                (rx, Served::Shared)
            } else if !force && cached && age < PRLIST_TTL_MS {
                return Ok((Served::Hit, None));
            } else if !force && now < err.retry_at {
                let why = err.error.clone().unwrap_or_else(|| "backing off".into());
                return stale_or_err(err, why);
            } else {
                let (tx, rx) = watch::channel(None);
                self.launch(&mut state, Launch { kind, force, now }, tx);
                (rx, Served::Fresh)
            };
            drop(state);

            started
        };
        let got = rx
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|value| value.clone())
            .unwrap_or_else(|| Err("read dropped".into()));
        match got {
            Ok(_) => Ok((served, None)),
            Err(why) => stale_or_err(self.lock().entries.entry(name).or_default(), why),
        }
    }

    /// Start a read of `kind` as the flight of its entry, after any flight already out; the receiver for its result.
    fn launch(
        &self,
        state: &mut State,
        Launch { kind, force, now }: Launch,
        tx: watch::Sender<Option<Result<u64, String>>>,
    ) {
        let name = kind.name();
        let prev = state
            .entries
            .entry(name)
            .or_default()
            .flight
            .take()
            .map(|field| field.rx);
        state.next_flight = state.next_flight.saturating_add(1);
        let id = state.next_flight;
        let rx = tx.subscribe();
        let queued_forced = Arc::new(AtomicBool::new(force && prev.is_some()));
        state.entries.entry(name).or_default().flight = Some(Flight {
            id,
            rx,
            queued_forced: Arc::clone(&queued_forced),
        });
        let this = self.clone();
        tokio::spawn(async move {
            // a forced read starts after the one already out, never joined to it
            if let Some(mut part) = prev {
                drop(part.wait_for(Option::is_some).await);
            }
            queued_forced.store(false, Ordering::SeqCst);
            // its own task, so a panic in a dependency ends this read as a failure instead of orphaning the flight
            let runner = this.clone();
            let result = tokio::spawn(async move { runner.run(kind, force).await })
                .await
                .unwrap_or_else(|_| Err("read aborted".into()));
            this.finish(name, id, now, &result);
            tx.send_replace(Some(result));
        });
    }

    fn finish(&self, name: &'static str, id: u64, started: u64, result: &Result<u64, String>) {
        let now = self.inner.deps.now();
        let mut state = self.lock();
        let err = state.entries.entry(name).or_default();
        match result {
            Ok(at) => {
                err.value = Some(*at);
                err.at_ms = Some(started);
                err.failures = 0;
                err.retry_at = 0;
                err.error = None;
            }
            Err(why) => {
                err.failures = err.failures.saturating_add(1);
                err.error = Some(why.clone());
                let wait = BACKOFF_BASE_MS
                    .saturating_mul(2_u64.saturating_pow(err.failures.saturating_sub(1).min(20)))
                    .min(BACKOFF_MAX_MS);
                err.retry_at = now.saturating_add(wait);
            }
        }
        if err.flight.as_ref().is_some_and(|field| field.id == id) {
            err.flight = None;
        }
        drop(state);
    }
}

const fn stale_or_err(entry: &Entry, why: String) -> Result<(Served, Option<String>), String> {
    if entry.value.is_some() {
        Ok((Served::Stale, Some(why)))
    } else {
        Err(why)
    }
}

/// The route `POST /refresh/prlist/<kind>[?force=1]`: the status and body. None when the path is not this route.
pub async fn handle_refresh_prlist<Deps: PrListDeps>(
    service: &PrListService<Deps>,
    path: &str,
    force: bool,
) -> Option<(u16, Value)> {
    let kind = PrListKind::parse(path.strip_prefix("/refresh/prlist/")?)?;
    Some(match service.refresh(kind, force).await {
        Ok((served, None)) => (200, json!({ "served": served.name() })),
        Ok((served, Some(error))) => (200, json!({ "served": served.name(), "error": error })),
        Err(error) => (502, json!({ "error": error })),
    })
}
