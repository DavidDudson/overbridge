//! The server's PR context bundles: one [`PrContext`] per PR, served until it is stale (port of `src/pr-context-store.ts`).
//! Pure over injected reads (GraphQL, the item store's probe, CI logs, git, the files), so the fake-clock tests need no network and
//! no disk. Single flight per PR; a rate-limit pause or a failed read serves the held bundle as stale instead of failing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use tokio::sync::watch;

use crate::context::{
    ConflictFacts, ContextCheck, ContextProbe, FailingCheck, Git, LogTarget, PrContext, RawContext,
    conflict_of, context_key_of, failing_rows, is_fresh, log_target_of,
};
use crate::error::{ReadError, StoreError};
use crate::query::Parsed;

/// Failing checks whose log is read per bundle.
pub const MAX_LOGS: usize = 6;
/// Log lines kept per failing check in the file; the render cuts it further unless `--full`.
pub const LOG_LINES: usize = 120;

/// What the store reads and writes, injected.
pub trait ContextDeps: Send + Sync + 'static {
    /// Git in one repo's clone.
    type Clone: Git + Send + Sync;
    /// One GraphQL read of a PR, through the item store so rate accounting is shared.
    fn graphql(
        &self,
        slug: &str,
        pr: u64,
    ) -> impl Future<Output = Result<Parsed<RawContext>, ReadError>> + Send;
    /// What the item store knows of the PR.
    fn probe(&self, slug: &str, pr: u64) -> Option<ContextProbe>;
    /// The log tail of a failing check, already rendered to [`LOG_LINES`] lines, or why it could not be read.
    fn logs(
        &self,
        slug: &str,
        target: &LogTarget,
    ) -> impl Future<Output = Result<String, ReadError>> + Send;
    /// Git in the server's clone of `slug`; none when no clone is registered.
    fn git(&self, slug: &str) -> Option<Self::Clone>;
    /// The stored bundle.
    fn read(&self, slug: &str, pr: u64) -> Option<PrContext>;
    /// Store a bundle.
    ///
    /// # Errors
    /// Why it could not be saved.
    fn write(&self, bundle: &PrContext) -> Result<(), StoreError>;
    /// The PRs of `slug` that have a bundle.
    fn list(&self, slug: &str) -> Vec<u64>;
    /// Why GitHub may not be called (the rate-limit gate), if it may not.
    fn paused(&self) -> Option<String>;
    /// Milliseconds since the epoch.
    fn now(&self) -> u64;
}

/// A served bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextOk {
    /// Always true.
    pub ok: bool,
    /// The bundle.
    pub bundle: PrContext,
    /// How old it is.
    pub age_ms: u64,
    /// Served though stale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stale: Option<bool>,
    /// Why it may be older than it looks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// No bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ContextFailed {
    /// Always false.
    pub ok: bool,
    /// Why.
    pub reason: String,
    /// The rate-limit gate refused.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
}

/// What `get` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ContextReply {
    /// A bundle, fresh or stale.
    Ok(Box<ContextOk>),
    /// None could be served.
    Failed(ContextFailed),
}

/// Store counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ContextStats {
    /// Bundles built.
    pub builds: u64,
    /// Served from the held bundle.
    pub hits: u64,
    /// Served stale.
    pub stale: u64,
    /// Builds that failed.
    pub failed: u64,
    /// PRs with a write not yet read again.
    pub dirty: usize,
}

/// Wait for the read that was out before this one, if any.
async fn wait_for(prev: Option<watch::Receiver<Option<ContextReply>>>) {
    if let Some(mut part) = prev {
        drop(part.wait_for(Option::is_some).await);
    }
}

struct Flight {
    id: u64,
    rx: watch::Receiver<Option<ContextReply>>,
}

#[derive(Default)]
struct State {
    flights: HashMap<String, Flight>,
    dirty: HashMap<String, u64>,
    seq: u64,
    next_flight: u64,
    builds: u64,
    hits: u64,
    stale: u64,
    failed: u64,
}

struct Inner<Deps> {
    deps: Deps,
    state: Mutex<State>,
}

/// The bundles of one server.
pub struct PrContextStore<Deps> {
    inner: Arc<Inner<Deps>>,
}

impl<Deps> Clone for PrContextStore<Deps> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<Deps> std::fmt::Debug for PrContextStore<Deps> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("PrContextStore").finish_non_exhaustive()
    }
}

/// Count one more event, stopping at the ceiling instead of wrapping.
const fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

fn key_of(slug: &str, pr: u64) -> String {
    format!("{slug}#{pr}")
}

fn failed(reason: String, paused: bool) -> ContextReply {
    ContextReply::Failed(ContextFailed {
        ok: false,
        reason,
        paused: paused.then_some(true),
    })
}

impl<Deps: ContextDeps> PrContextStore<Deps> {
    /// A store over `deps`.
    pub fn new(deps: Deps) -> Self {
        Self {
            inner: Arc::new(Inner {
                deps,
                state: Mutex::new(State::default()),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Counters.
    #[must_use]
    pub fn stats(&self) -> ContextStats {
        let state = self.lock();
        ContextStats {
            builds: state.builds,
            hits: state.hits,
            stale: state.stale,
            failed: state.failed,
            dirty: state.dirty.len(),
        }
    }

    /// A write the server knows of: the bundles of `numbers` (all of the repo's when empty) are read again next time. Resolves how many.
    #[must_use]
    pub fn invalidate(&self, slug: &str, numbers: &[u64]) -> usize {
        let targets: Vec<u64> = if numbers.is_empty() {
            self.inner.deps.list(slug)
        } else {
            numbers.to_vec()
        };
        let mut state = self.lock();
        for number in &targets {
            state.seq = state.seq.saturating_add(1);
            let seq = state.seq;
            state.dirty.insert(key_of(slug, *number), seq);
        }
        drop(state);

        targets.len()
    }

    /// The bundle of `slug#pr`: the held one while it answers, else read again (always, with `fresh`).
    pub async fn get(&self, slug: &str, pr: u64, fresh: bool) -> ContextReply {
        let mut rx = self.flight_of(slug, pr, fresh);
        rx.wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|value| value.clone())
            .unwrap_or_else(|| failed("read dropped".into(), false))
    }

    /// The read of `slug#pr` to wait on: the one already out unless `fresh`, else a new one.
    fn flight_of(&self, slug: &str, pr: u64, fresh: bool) -> watch::Receiver<Option<ContextReply>> {
        let key = key_of(slug, pr);
        let mut state = self.lock();
        let flight = match state.flights.get(&key) {
            Some(field) if !fresh => field.rx.clone(),
            _ => {
                state.next_flight = state.next_flight.saturating_add(1);
                let id = state.next_flight;
                let (tx, rx) = watch::channel(None);
                // a forced read starts after the call already out, never joined to it
                let prev = state
                    .flights
                    .insert(key.clone(), Flight { id, rx: rx.clone() })
                    .map(|field| field.rx);
                let (this, slug) = (self.clone(), slug.to_owned());
                tokio::spawn(async move {
                    wait_for(prev).await;
                    let reply = this.resolve(&slug, pr, fresh).await;
                    tx.send_replace(Some(reply));
                    this.land(&key, id);
                });
                rx
            }
        };
        drop(state);

        flight
    }

    /// Forget flight `id` of `key` once it has answered, unless a newer one replaced it.
    fn land(&self, key: &str, id: u64) {
        let mut state = self.lock();
        if state.flights.get(key).is_some_and(|field| field.id == id) {
            state.flights.remove(key);
        }
    }

    /// Mark a finished build: the write mark clears unless a write landed while the read was out (after `seen`).
    fn settle(&self, key: &str, seen: u64) {
        let mut state = self.lock();
        if state.dirty.get(key).copied().unwrap_or(0) <= seen {
            state.dirty.remove(key);
        }
        state.builds = state.builds.saturating_add(1);
    }

    async fn resolve(&self, slug: &str, pr: u64, fresh: bool) -> ContextReply {
        let deps = &self.inner.deps;
        let key = key_of(slug, pr);
        let held = deps.read(slug, pr);
        let now = deps.now();
        let probe = deps.probe(slug, pr);
        let dirty = self.lock().dirty.contains_key(&key);
        if let Some(byte) = &held
            && !fresh
            && is_fresh(byte, probe.as_ref(), dirty, now)
        {
            {
                let mut guard = self.lock();
                guard.hits = guard.hits.saturating_add(1);
            }
            return ContextReply::Ok(Box::new(ContextOk {
                ok: true,
                bundle: byte.clone(),
                age_ms: now.saturating_sub(byte.built_at),
                stale: None,
                note: None,
            }));
        }
        if let Some(why) = deps.paused() {
            return self.stale(held, why, true);
        }
        let seen = self.lock().seq;
        match self.build(slug, pr, held.as_ref()).await {
            Ok(bundle) => {
                let note = deps
                    .write(&bundle)
                    .err()
                    .map(|err| format!("bundle built but not saved: {err}"));
                self.settle(&key, seen);
                ContextReply::Ok(Box::new(ContextOk {
                    ok: true,
                    bundle,
                    age_ms: 0,
                    stale: None,
                    note,
                }))
            }
            Err(err) => {
                bump(&mut self.lock().failed);
                self.stale(held, err.to_string(), false)
            }
        }
    }

    fn stale(&self, held: Option<PrContext>, why: String, paused: bool) -> ContextReply {
        let Some(byte) = held else {
            return failed(why, paused);
        };
        {
            let mut guard = self.lock();
            guard.stale = guard.stale.saturating_add(1);
        }
        ContextReply::Ok(Box::new(ContextOk {
            ok: true,
            age_ms: self.inner.deps.now().saturating_sub(byte.built_at),
            bundle: byte,
            stale: Some(true),
            note: Some(why),
        }))
    }

    async fn build(
        &self,
        slug: &str,
        pr: u64,
        held: Option<&PrContext>,
    ) -> Result<PrContext, ReadError> {
        let deps = &self.inner.deps;
        let mut raw = deps.graphql(slug, pr).await?.value;
        let failed_rows = failing_rows(&raw.rows);
        let mut failing: Vec<FailingCheck> = Vec::new();
        let over = failed_rows.len() > MAX_LOGS;
        for row in failed_rows.into_iter().take(MAX_LOGS) {
            let mut check = FailingCheck {
                name: row.name.clone(),
                state: row.state.clone(),
                link: row.link.clone(),
                log_tail: None,
                log_error: None,
            };
            let kept = held.and_then(|head| {
                head.failing
                    .iter()
                    .find(|field| field.link == row.link && field.log_tail.is_some())
            });
            if let Some(tail) = kept.and_then(|check| check.log_tail.clone()) {
                check.log_tail = Some(tail);
            } else if let Some(target) = log_target_of(&row.link) {
                match deps.logs(slug, &target).await {
                    Ok(tail) => check.log_tail = Some(tail),
                    Err(why) => check.log_error = Some(why.to_string()),
                }
            } else {
                check.log_error = Some("not a GitHub Actions check: no log to read".into());
            }
            failing.push(check);
        }
        if over {
            raw.truncated.push("failing".into());
        }
        let conflict = match deps.git(slug) {
            Some(gate) => conflict_of(&gate, &raw.base_sha, &raw.head_sha).await,
            None => ConflictFacts {
                known: false,
                reason: Some(format!("no clone of {slug} is registered")),
                ..ConflictFacts::default()
            },
        };
        let key = context_key_of(&raw.head_sha, &raw.threads, &raw.reviews);
        Ok(PrContext {
            version: crate::context::CONTEXT_VERSION,
            slug: raw.slug,
            pr: raw.pr,
            title: raw.title,
            state: raw.state,
            url: raw.url,
            head_sha: raw.head_sha,
            base_ref: raw.base_ref,
            base_sha: raw.base_sha,
            mergeable: raw.mergeable,
            merge_state_status: raw.merge_state_status,
            checks: raw.checks,
            updated_at: raw.updated_at,
            built_at: deps.now(),
            key,
            threads: raw.threads,
            reviews: raw.reviews,
            requested: raw.requested,
            rows: raw
                .rows
                .into_iter()
                .map(|row| ContextCheck {
                    name: row.name,
                    bucket: row.bucket,
                    link: row.link,
                })
                .collect(),
            failing,
            conflict,
            truncated: raw.truncated,
        })
    }
}
