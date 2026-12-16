//! The server's PR context bundles: one [`PrContext`] per PR, served until it is stale (port of `src/pr-context-store.ts`).
//! Pure over injected reads (GraphQL, the item store's probe, CI logs, git, the files), so the fake-clock tests need no network and
//! no disk. Single flight per PR; a rate-limit pause or a failed read serves the held bundle as stale instead of failing.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use serde::Serialize;
use tokio::sync::watch;

use crate::context::{
    ConflictFacts, ContextCheck, ContextProbe, FailingCheck, Git, LogTarget, PrContext, RawContext,
    conflict_of, context_key_of, failing_rows, is_fresh, log_target_of,
};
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
    ) -> impl Future<Output = Result<Parsed<RawContext>, String>> + Send;
    /// What the item store knows of the PR.
    fn probe(&self, slug: &str, pr: u64) -> Option<ContextProbe>;
    /// The log tail of a failing check, already rendered to [`LOG_LINES`] lines, or why it could not be read.
    fn logs(
        &self,
        slug: &str,
        target: &LogTarget,
    ) -> impl Future<Output = Result<String, String>> + Send;
    /// Git in the server's clone of `slug`; none when no clone is registered.
    fn git(&self, slug: &str) -> Option<Self::Clone>;
    /// The stored bundle.
    fn read(&self, slug: &str, pr: u64) -> Option<PrContext>;
    /// Store a bundle.
    ///
    /// # Errors
    /// Why it could not be saved.
    fn write(&self, bundle: &PrContext) -> Result<(), String>;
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
#[expect(
    clippy::large_enum_variant,
    reason = "a short-lived reply; boxing the bundle would change nothing a caller sees"
)]
pub enum ContextReply {
    /// A bundle, fresh or stale.
    Ok(ContextOk),
    /// None could be served.
    Failed(ContextFailed),
}

/// Store counters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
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

struct Inner<D> {
    deps: D,
    state: Mutex<State>,
}

/// The bundles of one server.
pub struct PrContextStore<D> {
    inner: Arc<Inner<D>>,
}

impl<D> Clone for PrContextStore<D> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<D> std::fmt::Debug for PrContextStore<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PrContextStore").finish_non_exhaustive()
    }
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

impl<D: ContextDeps> PrContextStore<D> {
    /// A store over `deps`.
    pub fn new(deps: D) -> Self {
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
    pub fn stats(&self) -> ContextStats {
        let s = self.lock();
        ContextStats {
            builds: s.builds,
            hits: s.hits,
            stale: s.stale,
            failed: s.failed,
            dirty: s.dirty.len(),
        }
    }

    /// A write the server knows of: the bundles of `numbers` (all of the repo's when empty) are read again next time. Resolves how many.
    pub fn invalidate(&self, slug: &str, numbers: &[u64]) -> usize {
        let targets: Vec<u64> = if numbers.is_empty() {
            self.inner.deps.list(slug)
        } else {
            numbers.to_vec()
        };
        let mut s = self.lock();
        for n in &targets {
            s.seq += 1;
            let seq = s.seq;
            s.dirty.insert(key_of(slug, *n), seq);
        }
        targets.len()
    }

    /// The bundle of `slug#pr`: the held one while it answers, else read again (always, with `fresh`).
    pub async fn get(&self, slug: &str, pr: u64, fresh: bool) -> ContextReply {
        let key = key_of(slug, pr);
        let mut rx = {
            let mut s = self.lock();
            match s.flights.get(&key) {
                Some(f) if !fresh => f.rx.clone(),
                _ => {
                    s.next_flight += 1;
                    let id = s.next_flight;
                    let (tx, rx) = watch::channel(None);
                    // a forced read starts after the call already out, never joined to it
                    let prev = s
                        .flights
                        .insert(key.clone(), Flight { id, rx: rx.clone() })
                        .map(|f| f.rx);
                    let (this, slug) = (self.clone(), slug.to_owned());
                    tokio::spawn(async move {
                        if let Some(mut p) = prev {
                            drop(p.wait_for(Option::is_some).await);
                        }
                        let reply = this.resolve(&slug, pr, fresh).await;
                        tx.send_replace(Some(reply));
                        let mut s = this.lock();
                        if s.flights.get(&key).is_some_and(|f| f.id == id) {
                            s.flights.remove(&key);
                        }
                    });
                    rx
                }
            }
        };
        match rx.wait_for(Option::is_some).await {
            Ok(v) => v
                .clone()
                .unwrap_or_else(|| failed("read dropped".into(), false)),
            Err(_) => failed("read dropped".into(), false),
        }
    }

    async fn resolve(&self, slug: &str, pr: u64, fresh: bool) -> ContextReply {
        let deps = &self.inner.deps;
        let key = key_of(slug, pr);
        let held = deps.read(slug, pr);
        let now = deps.now();
        let probe = deps.probe(slug, pr);
        let dirty = self.lock().dirty.contains_key(&key);
        if let Some(b) = &held
            && !fresh
            && is_fresh(b, probe.as_ref(), dirty, now)
        {
            self.lock().hits += 1;
            return ContextReply::Ok(ContextOk {
                ok: true,
                bundle: b.clone(),
                age_ms: now.saturating_sub(b.built_at),
                stale: None,
                note: None,
            });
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
                    .map(|e| format!("bundle built but not saved: {e}"));
                {
                    let mut s = self.lock();
                    // a write that landed while this read was out is not covered by it
                    if s.dirty.get(&key).copied().unwrap_or(0) <= seen {
                        s.dirty.remove(&key);
                    }
                    s.builds += 1;
                }
                ContextReply::Ok(ContextOk {
                    ok: true,
                    bundle,
                    age_ms: 0,
                    stale: None,
                    note,
                })
            }
            Err(e) => {
                self.lock().failed += 1;
                self.stale(held, e, false)
            }
        }
    }

    fn stale(&self, held: Option<PrContext>, why: String, paused: bool) -> ContextReply {
        let Some(b) = held else {
            return failed(why, paused);
        };
        self.lock().stale += 1;
        ContextReply::Ok(ContextOk {
            ok: true,
            age_ms: self.inner.deps.now().saturating_sub(b.built_at),
            bundle: b,
            stale: Some(true),
            note: Some(why),
        })
    }

    async fn build(
        &self,
        slug: &str,
        pr: u64,
        held: Option<&PrContext>,
    ) -> Result<PrContext, String> {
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
            let kept = held.and_then(|h| {
                h.failing
                    .iter()
                    .find(|f| f.link == row.link && f.log_tail.is_some())
            });
            if let Some(tail) = kept.and_then(|k| k.log_tail.clone()) {
                check.log_tail = Some(tail);
            } else if let Some(target) = log_target_of(&row.link) {
                match deps.logs(slug, &target).await {
                    Ok(tail) => check.log_tail = Some(tail),
                    Err(why) => check.log_error = Some(why),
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
            Some(g) => conflict_of(&g, &raw.base_sha, &raw.head_sha).await,
            None => ConflictFacts {
                known: false,
                reason: Some(format!("no clone of {slug} is registered")),
                ..ConflictFacts::default()
            },
        };
        let key = context_key_of(&raw.head_sha, &raw.threads, &raw.reviews);
        Ok(PrContext {
            v: crate::context::CONTEXT_VERSION,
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
                .map(|r| ContextCheck {
                    name: r.name,
                    bucket: r.bucket,
                    link: r.link,
                })
                .collect(),
            failing,
            conflict,
            truncated: raw.truncated,
        })
    }
}
