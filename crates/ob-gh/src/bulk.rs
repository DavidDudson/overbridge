//! The server's item store (port of `GhBulk` in `src/gh-bulk.ts`).
//!
//! `read` splits a request into hits, stale entries (served while one refetch runs) and misses; every miss of a repo that
//! starts within one window goes out as one query. Pure over the injected [`GraphQl`] transport, clock and gate.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::client::{GhClient, GhError};
use crate::item::{GhItem, ItemKind};
use crate::query::{ITEMS_PER_QUERY, Parsed, SearchResult, build_items_query, parse_items};
use crate::rate::{Clock, Hold, RateGate};
use crate::time::parse_utc;

/// Where GraphQL queries go: [`GhClient`] in the server, a fake in tests.
pub trait GraphQl: Send + Sync + 'static {
    /// Run `query` and return the whole reply. `forced` is a refresh the user asked for, which a pause lets through once.
    fn query(
        &self,
        query: &str,
        variables: &Value,
        forced: bool,
    ) -> impl Future<Output = Result<Value, GhError>> + Send;
}

impl GraphQl for GhClient {
    async fn query(&self, query: &str, variables: &Value, forced: bool) -> Result<Value, GhError> {
        self.graphql(query, variables, forced).await
    }
}

/// How long things are held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GhBulkPolicy {
    /// How long an open item's meta (title, state, labels) is served without a read.
    pub meta_ttl_ms: u64,
    /// How long past the TTL a meta read may be served while a refetch runs.
    pub meta_stale_ms: u64,
    /// Live PR state (checks, mergeability, threads) while something still moves.
    pub state_ttl_ms: u64,
    /// Live PR state once checks are done and mergeability is known.
    pub state_settled_ttl_ms: u64,
    /// How long a list read is served.
    pub search_ttl_ms: u64,
    /// How long a number GitHub does not have is remembered.
    pub missing_ttl_ms: u64,
    /// 0: an immutable item is kept until evicted.
    pub immutable_ttl_ms: u64,
    /// Below this many GraphQL points left, only a miss is read.
    pub low_remaining: u64,
    /// Entries kept.
    pub max_entries: usize,
}

impl Default for GhBulkPolicy {
    fn default() -> Self {
        Self {
            meta_ttl_ms: 10 * 60_000,
            meta_stale_ms: 60 * 60_000,
            state_ttl_ms: 20_000,
            state_settled_ttl_ms: 2 * 60_000,
            search_ttl_ms: 2 * 60_000,
            missing_ttl_ms: 60_000,
            immutable_ttl_ms: 0,
            low_remaining: 300,
            max_entries: 5000,
        }
    }
}

/// What a read needs: `Meta` is the item's title, state and labels; `State` is a PR's live checks, mergeability and threads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    /// Title, state, labels.
    Meta,
    /// Live checks, mergeability, threads.
    State,
}

/// A held entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    /// The item, or `None` when GitHub has none.
    pub item: Option<GhItem>,
    /// When it was read (ms since the epoch).
    pub at: u64,
    /// A write the server knows of since: live state is stale, meta still serves.
    pub dirty: bool,
}

/// How long `h` serves `need`: forever (`u64::MAX`) for an immutable item, else per the policy.
#[must_use]
pub fn ttl_of(h: &Held, need: Need, p: &GhBulkPolicy) -> u64 {
    let Some(i) = &h.item else {
        return p.missing_ttl_ms;
    };
    if i.is_immutable() {
        return if p.immutable_ttl_ms == 0 {
            u64::MAX
        } else {
            p.immutable_ttl_ms
        };
    }
    if need == Need::Meta {
        return p.meta_ttl_ms;
    }
    if h.dirty {
        return 0;
    }
    let moving = i.kind == ItemKind::Pr
        && (matches!(i.checks.as_deref(), Some("PENDING" | "EXPECTED") | None)
            || i.mergeable.as_deref() == Some("UNKNOWN"));
    if i.kind == ItemKind::Issue {
        p.meta_ttl_ms
    } else if moving {
        p.state_ttl_ms
    } else {
        p.state_settled_ttl_ms
    }
}

/// What the caller asks of a read.
#[derive(Debug, Clone)]
pub struct ReadOptions {
    /// What the answer must cover.
    pub need: Need,
    /// Read live: ignore every TTL.
    pub fresh: bool,
    /// The answer must hold the body.
    pub body: bool,
    /// The answer must hold the closing links.
    pub links: bool,
    /// The caller's local commit per PR: an entry whose head differs is stale.
    pub heads: BTreeMap<u64, String>,
}

impl ReadOptions {
    /// A read of `need` with nothing else asked.
    #[must_use]
    pub const fn new(need: Need) -> Self {
        Self {
            need,
            fresh: false,
            body: false,
            links: false,
            heads: BTreeMap::new(),
        }
    }
}

/// Where an answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    /// Read just now.
    Live,
    /// Served from the store.
    Cache,
    /// Served past its TTL while a refetch runs, or because reads are held back.
    Stale,
}

/// One item's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemRead {
    /// The item, or `None` (JSON `null`) when GitHub has none.
    pub item: Option<GhItem>,
    /// 0 for a live read.
    pub age_ms: u64,
    /// Where it came from.
    pub source: Source,
}

/// The answer to a bulk read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BulkReply {
    /// What could be answered, by number.
    pub items: BTreeMap<u64, ItemRead>,
    /// Why some data is missing or old.
    pub error: Option<String>,
}

/// The store's counters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GhBulkStats {
    /// GraphQL calls made.
    pub calls: u64,
    /// Items asked of GitHub.
    pub items: u64,
    /// Points spent.
    pub points: u64,
    /// Reads served from the store.
    pub hits: u64,
    /// Reads served stale.
    pub stale: u64,
    /// Reads that went to GitHub.
    pub misses: u64,
    /// Entries seeded from another read.
    pub seeded: u64,
    /// Entries held.
    pub entries: usize,
    /// The last remaining-points figure GitHub reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remaining: Option<u64>,
    /// When those points come back (ms since the epoch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_at_ms: Option<u64>,
}

/// A list read's value: PRs by branch, or a search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListValue {
    /// PRs of each branch, in the order asked.
    Heads(Vec<(String, Vec<GhItem>)>),
    /// A search.
    Search(SearchResult),
}

impl ListValue {
    fn items(&self) -> Vec<&GhItem> {
        match self {
            Self::Heads(h) => h.iter().flat_map(|(_, v)| v).collect(),
            Self::Search(s) => s.items.iter().collect(),
        }
    }
}

/// A list read's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListRead {
    /// The list.
    pub value: ListValue,
    /// 0 for a live read.
    pub age_ms: u64,
    /// Why it is old, when the refresh failed or was held back.
    pub error: Option<String>,
}

struct Entry {
    held: Held,
    seq: u64,
}

struct Pending {
    numbers: BTreeSet<u64>,
    done: watch::Receiver<Option<Result<(), String>>>,
}

#[derive(Default)]
struct State {
    held: HashMap<(String, u64), Entry>,
    seq: u64,
    lists: HashMap<String, (u64, u64, ListValue)>,
    pending: HashMap<String, Pending>,
    counters: GhBulkStats,
}

struct Shared<T> {
    transport: T,
    gate: Arc<RateGate>,
    clock: Clock,
    policy: GhBulkPolicy,
    window: Duration,
    state: Mutex<State>,
}

/// The item store. Cheap to clone; clones share the store.
pub struct GhBulk<T: GraphQl> {
    shared: Arc<Shared<T>>,
}

impl<T: GraphQl> Clone for GhBulk<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T: GraphQl> std::fmt::Debug for GhBulk<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GhBulk")
            .field("policy", &self.shared.policy)
            .finish_non_exhaustive()
    }
}

fn message_of(e: &GhError) -> String {
    e.to_string()
}

impl<T: GraphQl> GhBulk<T> {
    /// A store over `transport`. Misses of one repo that start within `window` share a query.
    #[must_use]
    pub fn new(
        transport: T,
        gate: Arc<RateGate>,
        clock: Clock,
        policy: GhBulkPolicy,
        window: Duration,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                transport,
                gate,
                clock,
                policy,
                window,
                state: Mutex::new(State::default()),
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> u64 {
        (self.shared.clock)()
    }

    /// The counters.
    #[must_use]
    pub fn stats(&self) -> GhBulkStats {
        let s = self.lock();
        let mut out = s.counters;
        out.entries = s.held.len();
        if let Some((left, reset)) = self.shared.gate.points() {
            out.remaining = Some(left);
            out.reset_at_ms = Some(reset);
        }
        out
    }

    /// The held entry for an item, if any.
    #[must_use]
    pub fn peek(&self, repo: &str, n: u64) -> Option<Held> {
        self.lock()
            .held
            .get(&(repo.to_owned(), n))
            .map(|e| e.held.clone())
    }

    fn put(&self, s: &mut State, repo: &str, n: u64, item: Option<GhItem>) {
        s.seq += 1;
        let seq = s.seq;
        s.held.insert(
            (repo.to_owned(), n),
            Entry {
                held: Held {
                    item,
                    at: self.now(),
                    dirty: false,
                },
                seq,
            },
        );
        // the oldest-inserted entry goes first, but never an immutable one while a mutable one remains
        while s.held.len() > self.shared.policy.max_entries {
            let oldest = |only_mutable: bool| {
                s.held
                    .iter()
                    .filter(|(_, e)| {
                        !only_mutable || e.held.item.as_ref().is_none_or(|i| !i.is_immutable())
                    })
                    .min_by_key(|(_, e)| e.seq)
                    .map(|(k, _)| k.clone())
            };
            let Some(victim) = oldest(true).or_else(|| oldest(false)) else {
                break;
            };
            s.held.remove(&victim);
        }
    }

    /// Note an item another read already fetched (the claimed-PR batch), so a read of it costs no call.
    pub fn seed(&self, item: GhItem) {
        let mut s = self.lock();
        s.counters.seeded += 1;
        let (repo, n) = (item.repo.clone(), item.number);
        self.put(&mut s, &repo, n, Some(item));
    }

    /// Drop what a write may have changed: `numbers` are forgotten, and with none every open PR's live state is marked
    /// stale. Returns how many entries it touched.
    pub fn invalidate(&self, repo: &str, numbers: &[u64]) -> usize {
        let mut s = self.lock();
        let mut touched = 0;
        let keys: Vec<(String, u64)> = s.held.keys().filter(|(r, _)| r == repo).cloned().collect();
        for key in keys {
            if !numbers.is_empty() {
                if numbers.contains(&key.1) {
                    s.held.remove(&key);
                    touched += 1;
                }
            } else if let Some(e) = s.held.get_mut(&key)
                && e.held
                    .item
                    .as_ref()
                    .is_some_and(|i| i.kind == ItemKind::Pr && !i.is_immutable())
            {
                e.held.dirty = true;
                touched += 1;
            }
        }
        touched
    }

    fn usable(&self, h: Option<&Held>, r: &ReadOptions, n: u64, soft: bool) -> Verdict {
        let Some(h) = h else { return Verdict::Miss };
        if h.item.as_ref().is_some_and(|i| !i.answers(r.body, r.links)) || r.fresh {
            return Verdict::Miss;
        }
        let item_open = h.item.as_ref().is_some_and(|i| !i.is_immutable());
        // a write the server knows of since: live state is read again, whatever its age
        if h.dirty && r.need == Need::State && item_open {
            return if soft { Verdict::Stale } else { Verdict::Miss };
        }
        let age = self.now().saturating_sub(h.at);
        let ttl = ttl_of(h, r.need, &self.shared.policy);
        let wrong_head = match (
            r.heads.get(&n),
            h.item.as_ref().and_then(|i| i.head_sha.as_ref()),
        ) {
            (Some(want), Some(have)) => want != have,
            _ => false,
        };
        if age <= ttl && !wrong_head {
            return Verdict::Hit;
        }
        // low on points: keep serving what is held until the reset, a miss is the only read
        if soft {
            return Verdict::Stale;
        }
        if r.need == Need::Meta
            && h.item.is_some()
            && age <= ttl.saturating_add(self.shared.policy.meta_stale_ms)
            && !wrong_head
        {
            return Verdict::Stale;
        }
        Verdict::Miss
    }

    fn hold(&self) -> Option<Hold> {
        self.shared.gate.hold(self.shared.policy.low_remaining)
    }

    /// Read `numbers` of `repo`. A held answer is served as it is; the rest is read in one query.
    pub async fn read(&self, repo: &str, numbers: &[u64], r: &ReadOptions) -> BulkReply {
        let mut uniq: Vec<u64> = Vec::with_capacity(numbers.len());
        for n in numbers {
            if !uniq.contains(n) {
                uniq.push(*n);
            }
        }
        let hold = if r.fresh { None } else { self.hold() };
        let mut items = BTreeMap::new();
        let mut wait = Vec::new();
        let mut background = Vec::new();
        {
            let mut s = self.lock();
            for n in uniq {
                let h = s.held.get(&(repo.to_owned(), n)).map(|e| e.held.clone());
                let verdict = self.usable(h.as_ref(), r, n, hold.is_some());
                let serves = h
                    .as_ref()
                    .is_some_and(|h| h.item.as_ref().is_none_or(|i| i.answers(r.body, r.links)));
                match (verdict, &h) {
                    (Verdict::Miss, Some(h)) if hold.is_some() && serves => {
                        // held back: whatever is held beats an error
                        items.insert(
                            n,
                            ItemRead {
                                item: h.item.clone(),
                                age_ms: self.now().saturating_sub(h.at),
                                source: Source::Stale,
                            },
                        );
                        s.counters.stale += 1;
                    }
                    (Verdict::Miss, _) if hold.as_ref().is_some_and(|h| h.hard) => {
                        // paused: nothing is read, and the reply says why
                    }
                    (Verdict::Miss, _) => wait.push(n),
                    (v, Some(h)) => {
                        let source = if v == Verdict::Hit {
                            Source::Cache
                        } else {
                            Source::Stale
                        };
                        items.insert(
                            n,
                            ItemRead {
                                item: h.item.clone(),
                                age_ms: self.now().saturating_sub(h.at),
                                source,
                            },
                        );
                        if v == Verdict::Hit {
                            s.counters.hits += 1;
                        } else {
                            s.counters.stale += 1;
                            background.push(n);
                        }
                    }
                    (_, None) => {}
                }
            }
            s.counters.misses += wait.len() as u64;
        }
        let mut error = hold.as_ref().map(|h| h.reason.clone());
        if !wait.is_empty() {
            if let Err(e) = self.fetch_items(repo, &wait, r.fresh).await {
                error = Some(e);
            }
            let s = self.lock();
            for n in &wait {
                if let Some(e) = s.held.get(&(repo.to_owned(), *n)) {
                    items.insert(
                        *n,
                        ItemRead {
                            item: e.held.item.clone(),
                            age_ms: self.now().saturating_sub(e.held.at),
                            source: Source::Live,
                        },
                    );
                }
            }
        }
        if !background.is_empty() && hold.is_none() {
            let (this, repo) = (self.clone(), repo.to_owned());
            tokio::spawn(async move {
                this.fetch_items(&repo, &background, false)
                    .await
                    .unwrap_or_default();
            });
        }
        BulkReply { items, error }
    }

    /// A cached list (PRs of branches, or a search): one query each, held `search_ttl_ms`.
    ///
    /// # Errors
    /// The load's error, or the pause's reason, when nothing is held to serve instead.
    pub async fn list<F, Fut>(&self, key: &str, fresh: bool, load: F) -> Result<ListRead, String>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<ListValue, String>>,
    {
        let held = self
            .lock()
            .lists
            .get(key)
            .map(|(_, at, v)| (*at, v.clone()));
        let age = held
            .as_ref()
            .map_or(u64::MAX, |(at, _)| self.now().saturating_sub(*at));
        let paused = if fresh { None } else { self.hold() };
        if let Some((_, value)) = &held
            && !fresh
            && (age <= self.shared.policy.search_ttl_ms || paused.is_some())
        {
            self.lock().counters.hits += 1;
            return Ok(ListRead {
                value: value.clone(),
                age_ms: age,
                error: paused.map(|h| h.reason),
            });
        }
        if let Some(h) = paused.filter(|h| h.hard) {
            return Err(h.reason);
        }
        match load().await {
            Ok(value) => {
                let mut s = self.lock();
                let now = self.now();
                s.seq += 1;
                let seq = s.seq;
                // an existing key keeps its place in the eviction order
                let seq = s.lists.get(key).map_or(seq, |(old, _, _)| *old);
                s.lists.insert(key.to_owned(), (seq, now, value.clone()));
                // what a list returns is a full item: later single reads of them are hits
                for i in value.items() {
                    self.put(&mut s, &i.repo, i.number, Some(i.clone()));
                }
                while s.lists.len() > 200 {
                    let Some(oldest) = s
                        .lists
                        .iter()
                        .min_by_key(|(_, (seq, _, _))| *seq)
                        .map(|(k, _)| k.clone())
                    else {
                        break;
                    };
                    s.lists.remove(&oldest);
                }
                Ok(ListRead {
                    value,
                    age_ms: 0,
                    error: None,
                })
            }
            Err(error) => match held {
                Some((_, value)) => Ok(ListRead {
                    value,
                    age_ms: age,
                    error: Some(error),
                }),
                None => Err(error),
            },
        }
    }

    /// One GraphQL call for `numbers`, joined with every other miss of the repo that starts within the window.
    async fn fetch_items(&self, repo: &str, numbers: &[u64], forced: bool) -> Result<(), String> {
        let mut done = {
            let mut s = self.lock();
            if let Some(cur) = s.pending.get_mut(repo) {
                cur.numbers.extend(numbers.iter().copied());
                cur.done.clone()
            } else {
                let (tx, rx) = watch::channel(None);
                s.pending.insert(
                    repo.to_owned(),
                    Pending {
                        numbers: numbers.iter().copied().collect(),
                        done: rx.clone(),
                    },
                );
                let (this, repo) = (self.clone(), repo.to_owned());
                tokio::spawn(async move {
                    tokio::time::sleep(this.shared.window).await;
                    let all: Vec<u64> = this
                        .lock()
                        .pending
                        .remove(&repo)
                        .map_or_default(|p| p.numbers.into_iter().collect());
                    let result = this.run_items(&repo, &all, forced).await;
                    tx.send(Some(result)).unwrap_or_default();
                });
                rx
            }
        };
        match done.wait_for(Option::is_some).await {
            Ok(v) => v.clone().unwrap_or(Ok(())),
            Err(_) => Err("GitHub read was dropped".into()),
        }
    }

    async fn run_items(&self, repo: &str, all: &[u64], forced: bool) -> Result<(), String> {
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        for page in all.chunks(ITEMS_PER_QUERY) {
            let vars = json!({ "owner": owner, "name": name });
            let parsed = self
                .query(&build_items_query(page), &vars, forced, |v| {
                    parse_items(v, repo, page)
                })
                .await?;
            let mut s = self.lock();
            s.counters.items += page.len() as u64;
            for (n, item) in parsed.value {
                self.put(&mut s, repo, n, item);
            }
        }
        Ok(())
    }

    /// Run one query, note its cost, and parse its reply. A failure reaches the rate gate through the transport.
    ///
    /// # Errors
    /// The failure's text.
    pub async fn query<P>(
        &self,
        query: &str,
        variables: &Value,
        forced: bool,
        parse: impl FnOnce(&Value) -> Result<Parsed<P>, String>,
    ) -> Result<Parsed<P>, String> {
        let reply = self.shared.transport.query(query, variables, forced).await;
        self.lock().counters.calls += 1;
        let reply = reply.map_err(|e| message_of(&e))?;
        let parsed = parse(&reply)?;
        self.lock().counters.points += parsed.cost.unwrap_or(0);
        if let (Some(left), Some(reset)) = (
            parsed.remaining,
            parsed.reset_at.as_deref().and_then(parse_utc),
        ) {
            self.shared.gate.note_points(left, reset);
        }
        Ok(parsed)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Hit,
    Stale,
    Miss,
}
