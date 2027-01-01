//! The server's item store.
//!
//! `read` splits a request into hits, stale entries (served while one refetch runs) and misses; a repo's misses
//! starting within one window go out as one query. Pure over [`GraphQl`], clock and gate.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::client::{GhClient, GhError};
use crate::query::{ITEMS_PER_QUERY, Parsed, SearchResult, build_items_query, finish, parse_items};
use crate::rate::{Clock, Hold, RateGate};
use crate::read_error::ReadError;
use ob_forge::{ForgeItem, ItemKind};
use ob_time::parse_utc;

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
    pub item: Option<ForgeItem>,
    /// When it was read (ms since the epoch).
    pub at: u64,
    /// A write the server knows of since: live state is stale, meta still serves.
    pub dirty: bool,
}

/// How long `h` serves `need`: forever (`u64::MAX`) for an immutable item, else per the policy.
#[must_use]
pub fn ttl_of(held: &Held, need: Need, gh_bulk_policy: &GhBulkPolicy) -> u64 {
    let Some(index) = &held.item else {
        return gh_bulk_policy.missing_ttl_ms;
    };
    if index.is_immutable() {
        return if gh_bulk_policy.immutable_ttl_ms == 0 {
            u64::MAX
        } else {
            gh_bulk_policy.immutable_ttl_ms
        };
    }
    if need == Need::Meta {
        return gh_bulk_policy.meta_ttl_ms;
    }
    if held.dirty {
        return 0;
    }
    let moving = index.kind == ItemKind::Pr
        && (matches!(index.checks.as_deref(), Some("PENDING" | "EXPECTED") | None)
            || index.mergeable.as_deref() == Some("UNKNOWN"));
    if index.kind == ItemKind::Issue {
        gh_bulk_policy.meta_ttl_ms
    } else if moving {
        gh_bulk_policy.state_ttl_ms
    } else {
        gh_bulk_policy.state_settled_ttl_ms
    }
}

/// What the caller asks of a read.
#[derive(Debug, Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent demand on the answer, and any mix of them is valid"
)]
pub struct ReadOptions {
    /// What the answer must cover.
    pub need: Need,
    /// Read live: ignore every TTL.
    pub fresh: bool,
    /// The answer must hold the body.
    pub body: bool,
    /// The answer must hold the closing links.
    pub links: bool,
    /// The answer must hold the comments, which a list read stores an item without.
    pub comments: bool,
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
            comments: false,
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
    pub item: Option<ForgeItem>,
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
    Heads(Vec<(String, Vec<ForgeItem>)>),
    /// A search.
    Search(SearchResult),
    /// A whole reply whose rows are not full items, so nothing is seeded from it.
    Raw(Value),
}

impl ListValue {
    fn items(&self) -> Vec<&ForgeItem> {
        match self {
            Self::Heads(head) => head.iter().flat_map(|(_, value)| value).collect(),
            Self::Search(search) => search.items.iter().collect(),
            Self::Raw(_) => Vec::new(),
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
    done: watch::Receiver<Option<Result<(), ReadError>>>,
}

struct ListEntry {
    seq: u64,
    at: u64,
    value: ListValue,
    /// A write since the read: served only when a new read fails or is held back.
    dirty: bool,
}

/// One load of a list in progress. Whoever takes the lock first loads; the rest find its result there.
type Flight = Arc<tokio::sync::Mutex<Option<Result<ListRead, ReadError>>>>;

#[derive(Default)]
struct State {
    held: HashMap<(String, u64), Entry>,
    seq: u64,
    lists: HashMap<String, ListEntry>,
    flights: HashMap<String, Flight>,
    pending: HashMap<String, Pending>,
    counters: GhBulkStats,
}

/// The oldest-inserted held entry, only among mutable ones when `only_mutable`.
fn oldest_key(held: &HashMap<(String, u64), Entry>, only_mutable: bool) -> Option<(String, u64)> {
    held.iter()
        .filter(|(_, entry)| {
            !only_mutable
                || entry
                    .held
                    .item
                    .as_ref()
                    .is_none_or(|item| !item.is_immutable())
        })
        .min_by_key(|(_, entry)| entry.seq)
        .map(|(key, _)| key.clone())
}

/// Whether `key` is `<kind>:<repo>:...` for `repo`.
fn names(key: &str, repo: &str) -> bool {
    key.split(':')
        .nth(1)
        .is_some_and(|named| named.eq_ignore_ascii_case(repo))
}

/// Held lists matching `changed` are read again, and a read of one already on its way, which may predate the
/// change, is neither joined nor stored. Returns how many held lists matched.
fn outdate(state: &mut State, changed: impl Fn(&str) -> bool) -> usize {
    let matched = state
        .lists
        .iter_mut()
        .filter(|(key, _)| changed(key))
        .map(|(_, entry)| entry.dirty = true)
        .count();
    state.flights.retain(|key, _| !changed(key));

    matched
}

/// Whether a write to `repo` may change the list under `key`: `<kind>:<repo>:...`, or a search or a query of
/// the daemon's own, which may name any repo.
fn list_reads(key: &str, repo: &str) -> bool {
    // callers differ in the case of a slug, and GitHub does not
    key.starts_with("search:") || key.starts_with("raw:") || names(key, repo)
}

/// Drop the oldest-inserted lists until at most 200 remain.
fn trim_lists(lists: &mut HashMap<String, ListEntry>) {
    while lists.len() > 200 {
        let Some(oldest) = lists
            .iter()
            .min_by_key(|(_, entry)| entry.seq)
            .map(|(key, _)| key.clone())
        else {
            break;
        };
        lists.remove(&oldest);
    }
}

struct Shared<Transport> {
    transport: Transport,
    gate: Arc<RateGate>,
    clock: Clock,
    policy: GhBulkPolicy,
    window: Duration,
    state: Mutex<State>,
}

/// The item store. Cheap to clone; clones share the store.
pub struct GhBulk<Transport: GraphQl> {
    shared: Arc<Shared<Transport>>,
}

impl<Transport: GraphQl> Clone for GhBulk<Transport> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<Transport: GraphQl> std::fmt::Debug for GhBulk<Transport> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("GhBulk")
            .field("policy", &self.shared.policy)
            .finish_non_exhaustive()
    }
}

/// Count one more event, stopping at the ceiling instead of wrapping.
const fn bump(counter: &mut u64) {
    *counter = counter.saturating_add(1);
}

impl<Transport: GraphQl> GhBulk<Transport> {
    /// A store over `transport`. Misses of one repo that start within `window` share a query.
    #[must_use]
    pub fn new(
        transport: Transport,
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
        let mut out = {
            let state = self.lock();
            GhBulkStats {
                entries: state.held.len(),
                ..state.counters
            }
        };
        if let Some((left, reset)) = self.shared.gate.points() {
            out.remaining = Some(left);
            out.reset_at_ms = Some(reset);
        }
        out
    }

    /// The held entry for an item, if any.
    #[must_use]
    pub fn peek(&self, repo: &str, number: u64) -> Option<Held> {
        self.lock()
            .held
            .get(&(repo.to_owned(), number))
            .map(|entry| entry.held.clone())
    }

    fn put(&self, state: &mut State, repo: &str, number: u64, item: Option<ForgeItem>) {
        state.seq = state.seq.saturating_add(1);
        let seq = state.seq;
        state.held.insert(
            (repo.to_owned(), number),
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
        while state.held.len() > self.shared.policy.max_entries {
            let Some(victim) =
                oldest_key(&state.held, true).or_else(|| oldest_key(&state.held, false))
            else {
                break;
            };
            state.held.remove(&victim);
        }
    }

    /// Note an item another read already fetched (the claimed-PR batch), so a read of it costs no call.
    pub fn seed(&self, item: ForgeItem) {
        let (repo, number) = (item.repo.clone(), item.number);
        let mut state = self.lock();
        state.counters.seeded = state.counters.seeded.saturating_add(1);
        self.put(&mut state, &repo, number, Some(item));
        drop(state);
    }

    /// Drop what a write may have changed: forget `numbers`, or with none mark every open PR's live state stale.
    /// Returns entries touched.
    #[must_use]
    pub fn invalidate(&self, repo: &str, numbers: &[u64]) -> usize {
        let mut state = self.lock();
        let mut touched = 0_usize;
        let keys: Vec<(String, u64)> = state
            .held
            .keys()
            .filter(|(repo_name, _)| repo_name == repo)
            .cloned()
            .collect();
        for key in keys {
            if numbers.contains(&key.1) {
                state.held.remove(&key);
                touched = touched.saturating_add(1);
            } else if numbers.is_empty()
                && let Some(entry) = state.held.get_mut(&key)
                && entry
                    .held
                    .item
                    .as_ref()
                    .is_some_and(|item| item.kind == ItemKind::Pr && !item.is_immutable())
            {
                entry.held.dirty = true;
                touched = touched.saturating_add(1);
            }
        }
        // a write can move an item in or out of a held list
        let lists = outdate(&mut state, |key| list_reads(key, repo));
        if !numbers.is_empty() {
            touched = touched.saturating_add(lists);
        }
        drop(state);

        touched
    }

    fn usable(
        &self,
        held: Option<&Held>,
        read_options: &ReadOptions,
        number: u64,
        soft: bool,
    ) -> Verdict {
        let Some(held) = held else {
            return Verdict::Miss;
        };
        if held.item.as_ref().is_some_and(|item| {
            !item.answers(read_options.body || read_options.links)
                || (read_options.comments && item.comments.is_none())
        }) || read_options.fresh
        {
            return Verdict::Miss;
        }
        let item_open = held.item.as_ref().is_some_and(|item| !item.is_immutable());
        // a write the server knows of since: live state is read again, whatever its age
        if held.dirty && read_options.need == Need::State && item_open {
            return if soft { Verdict::Stale } else { Verdict::Miss };
        }
        let age = self.now().saturating_sub(held.at);
        let ttl = ttl_of(held, read_options.need, &self.shared.policy);
        let wrong_head = match (
            read_options.heads.get(&number),
            held.item.as_ref().and_then(|item| item.head_sha.as_ref()),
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
        if read_options.need == Need::Meta
            && held.item.is_some()
            && age <= ttl.saturating_add(self.shared.policy.meta_stale_ms)
            && !wrong_head
        {
            return Verdict::Stale;
        }
        Verdict::Miss
    }

    pub(crate) fn hold(&self) -> Option<Hold> {
        self.shared.gate.hold(self.shared.policy.low_remaining)
    }

    /// Sort each number into served now, to read, or to refresh behind the reply.
    fn sort_numbers(&self, uniq: Vec<u64>, request: &ReadRequest<'_>) -> Sorted {
        let mut sorted = Sorted::default();
        let mut state = self.lock();
        for number in uniq {
            let current = state
                .held
                .get(&(request.repo.to_owned(), number))
                .map(|entry| entry.held.clone());
            match self.sort_one(current.as_ref(), request, number) {
                Disposition::Skip => {}
                Disposition::Wait => sorted.wait.push(number),
                Disposition::Fallback(read) => {
                    sorted.items.insert(number, read);
                    state.counters.stale = state.counters.stale.saturating_add(1);
                }
                Disposition::Hit(read) => {
                    sorted.items.insert(number, read);
                    state.counters.hits = state.counters.hits.saturating_add(1);
                }
                Disposition::Stale(read) => {
                    sorted.items.insert(number, read);
                    state.counters.stale = state.counters.stale.saturating_add(1);
                    sorted.background.push(number);
                }
            }
        }
        state.counters.misses = state
            .counters
            .misses
            .saturating_add(u64::try_from(sorted.wait.len()).unwrap_or(u64::MAX));
        sorted
    }

    fn sort_one(
        &self,
        current: Option<&Held>,
        request: &ReadRequest<'_>,
        number: u64,
    ) -> Disposition {
        let options = request.options;
        let verdict = self.usable(current, options, number, request.hold.is_some());
        let read_of = |held: &Held, source| ItemRead {
            item: held.item.clone(),
            age_ms: self.now().saturating_sub(held.at),
            source,
        };
        match (verdict, current) {
            (Verdict::Miss, Some(held))
                if request.hold.is_some()
                    && held
                        .item
                        .as_ref()
                        .is_none_or(|item| item.answers(options.body || options.links)) =>
            {
                // held back: whatever is held beats an error
                Disposition::Fallback(read_of(held, Source::Stale))
            }
            // paused: nothing is read, and the reply says why
            (Verdict::Miss, _) if request.hold.is_some_and(|held| held.hard) => Disposition::Skip,
            (Verdict::Miss, _) => Disposition::Wait,
            (Verdict::Hit, Some(held)) => Disposition::Hit(read_of(held, Source::Cache)),
            (_, Some(held)) => Disposition::Stale(read_of(held, Source::Stale)),
            (_, None) => Disposition::Skip,
        }
    }

    /// Add what a live read just stored for `wait`.
    fn add_live(&self, repo: &str, wait: &[u64], items: &mut BTreeMap<u64, ItemRead>) {
        let state = self.lock();
        for number in wait {
            if let Some(entry) = state.held.get(&(repo.to_owned(), *number)) {
                items.insert(
                    *number,
                    ItemRead {
                        item: entry.held.item.clone(),
                        age_ms: self.now().saturating_sub(entry.held.at),
                        source: Source::Live,
                    },
                );
            }
        }
    }

    /// Read `numbers` of `repo`. A held answer is served as it is; the rest is read in one query.
    pub async fn read(&self, repo: &str, numbers: &[u64], read_options: &ReadOptions) -> BulkReply {
        let hold = if read_options.fresh {
            None
        } else {
            self.hold()
        };
        let request = ReadRequest {
            repo,
            options: read_options,
            hold: hold.as_ref(),
        };
        let Sorted {
            mut items,
            wait,
            background,
        } = self.sort_numbers(unique(numbers), &request);
        let mut error = hold.as_ref().map(|held| held.reason.clone());
        if !wait.is_empty() {
            if let Err(err) = self.fetch_items(repo, &wait, read_options.fresh).await {
                error = Some(err.to_string());
            }
            self.add_live(repo, &wait, &mut items);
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

    /// A cached list (PRs of branches, a search, a light read): one query each, held `search_ttl_ms` or until a write
    /// invalidates it. Calls for one key that overlap share one load. A `fresh` call never joins a load that started
    /// before it.
    ///
    /// # Errors
    /// The load's error, or the pause's reason, when nothing is held to serve instead.
    pub async fn list<Load, Fut>(
        &self,
        key: &str,
        fresh: bool,
        load: Load,
    ) -> Result<ListRead, ReadError>
    where
        Load: FnOnce() -> Fut,
        Fut: Future<Output = Result<ListValue, ReadError>>,
    {
        if !fresh && let Some(answer) = self.held_list(key) {
            return answer;
        }
        let flight = {
            let mut state = self.lock();
            if fresh {
                state.flights.remove(key);
            }
            Arc::clone(state.flights.entry(key.to_owned()).or_default())
        };
        let mut landed = flight.lock().await;
        if let Some(answer) = landed.as_ref() {
            return answer.clone();
        }
        // a flight that landed since the check above has stored its answer
        let stored = (!fresh).then(|| self.held_list(key)).flatten();
        let answer = match stored {
            Some(answer) => answer,
            None => self.load_list(key, &flight, load).await,
        };
        *landed = Some(answer.clone());
        drop(landed);
        let mut state = self.lock();
        if state
            .flights
            .get(key)
            .is_some_and(|now| Arc::ptr_eq(now, &flight))
        {
            state.flights.remove(key);
        }
        drop(state);

        answer
    }

    /// The answer that needs no read: a held list within its TTL, or anything held while reads are held back.
    fn held_list(&self, key: &str) -> Option<Result<ListRead, ReadError>> {
        let paused = self.hold();
        let mut state = self.lock();
        let found = state.lists.get(key).and_then(|entry| {
            let age = self.now().saturating_sub(entry.at);
            let current = !entry.dirty && age <= self.shared.policy.search_ttl_ms;

            (current || paused.is_some()).then(|| (age, entry.value.clone()))
        });
        let Some((age_ms, value)) = found else {
            drop(state);
            return paused
                .filter(|hold| hold.hard)
                .map(|hold| Err(GhError::Paused(hold.reason).into()));
        };
        bump(&mut state.counters.hits);
        drop(state);

        Some(Ok(ListRead {
            value,
            age_ms,
            error: paused.map(|hold| hold.reason),
        }))
    }

    async fn load_list<Load, Fut>(
        &self,
        key: &str,
        flight: &Flight,
        load: Load,
    ) -> Result<ListRead, ReadError>
    where
        Load: FnOnce() -> Fut,
        Fut: Future<Output = Result<ListValue, ReadError>>,
    {
        match load().await {
            Ok(value) => {
                self.keep_list(key, flight, &value);

                Ok(ListRead {
                    value,
                    age_ms: 0,
                    error: None,
                })
            }
            Err(error) => {
                let state = self.lock();
                let held = state.lists.get(key).map(|entry| ListRead {
                    value: entry.value.clone(),
                    age_ms: self.now().saturating_sub(entry.at),
                    error: Some(error.to_string()),
                });
                drop(state);

                held.ok_or(error)
            }
        }
    }

    /// Store what `flight` read, unless a write or a fresh read has replaced it since it started.
    fn keep_list(&self, key: &str, flight: &Flight, value: &ListValue) {
        let mut state = self.lock();
        if !state
            .flights
            .get(key)
            .is_some_and(|now| Arc::ptr_eq(now, flight))
        {
            return;
        }
        let at = self.now();
        state.seq = state.seq.saturating_add(1);
        // an existing key keeps its place in the eviction order
        let seq = state.lists.get(key).map_or(state.seq, |old| old.seq);
        state.lists.insert(
            key.to_owned(),
            ListEntry {
                seq,
                at,
                value: value.clone(),
                dirty: false,
            },
        );
        // what a list returns is a full item: later single reads of them are hits
        for index in value.items() {
            self.put(&mut state, &index.repo, index.number, Some(index.clone()));
        }
        trim_lists(&mut state.lists);
        drop(state);
    }

    pub(crate) fn outdate_light(&self, repo: &str) {
        let _outdated: usize = outdate(&mut self.lock(), |key| {
            key.starts_with("light:") && names(key, repo)
        });
    }

    /// A query read as a list under `key`, answering with the whole reply: its errors are the caller's to read.
    ///
    /// # Errors
    /// As [`Self::list`].
    pub async fn raw(
        &self,
        key: &str,
        (query, variables): (&str, &Value),
        fresh: bool,
        check: impl Fn(&Value) -> Result<(), String> + Send + Sync,
    ) -> Result<ListRead, ReadError> {
        self.list(key, fresh, || async move {
            let parsed = self
                .query(query, variables, fresh, |reply| {
                    // a reply its caller cannot use is never held over the last good one
                    check(reply)?;
                    Ok(finish(
                        reply.clone(),
                        reply.get("data").unwrap_or(&Value::Null),
                    ))
                })
                .await?;
            Ok(ListValue::Raw(parsed.value))
        })
        .await
    }

    /// After the join window, one read for every number pending on `repo`; the result goes to `tx`.
    fn spawn_window(
        &self,
        repo: String,
        forced: bool,
        tx: watch::Sender<Option<Result<(), ReadError>>>,
    ) {
        let this = self.clone();
        tokio::spawn(async move {
            tokio::time::sleep(this.shared.window).await;
            let all: Vec<u64> = this
                .lock()
                .pending
                .remove(&repo)
                .map_or_default(|pulls| pulls.numbers.into_iter().collect());
            let result = this.run_items(&repo, &all, forced).await;
            tx.send(Some(result)).unwrap_or_default();
        });
    }

    /// One GraphQL call for `numbers`, joined with every other miss of the repo that starts within the window.
    async fn fetch_items(
        &self,
        repo: &str,
        numbers: &[u64],
        forced: bool,
    ) -> Result<(), ReadError> {
        let (mut done, window) = {
            let mut state = self.lock();
            let joined = if let Some(cur) = state.pending.get_mut(repo) {
                cur.numbers.extend(numbers.iter().copied());
                (cur.done.clone(), None)
            } else {
                let (tx, rx) = watch::channel(None);
                state.pending.insert(
                    repo.to_owned(),
                    Pending {
                        numbers: numbers.iter().copied().collect(),
                        done: rx.clone(),
                    },
                );
                (rx, Some(tx))
            };
            drop(state);

            joined
        };
        if let Some(tx) = window {
            self.spawn_window(repo.to_owned(), forced, tx);
        }
        done.wait_for(Option::is_some).await.map_or_else(
            |_| Err(ReadError::Failed("GitHub read was dropped".into())),
            |value| value.clone().unwrap_or(Ok(())),
        )
    }

    async fn run_items(&self, repo: &str, all: &[u64], forced: bool) -> Result<(), ReadError> {
        let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
        for page in all.chunks(ITEMS_PER_QUERY) {
            let vars = json!({ "owner": owner, "name": name });
            let parsed = self
                .query(&build_items_query(page), &vars, forced, |value| {
                    parse_items(value, repo, page)
                })
                .await?;
            let mut state = self.lock();
            state.counters.items = state
                .counters
                .items
                .saturating_add(u64::try_from(page.len()).unwrap_or(u64::MAX));
            for (number, item) in parsed.value {
                self.put(&mut state, repo, number, item);
            }
            drop(state);
        }
        Ok(())
    }

    /// Run one query, note its cost and parse the reply; a failure reaches the rate gate through the transport.
    ///
    /// # Errors
    /// The transport's failure, or the parser's.
    pub async fn query<Payload>(
        &self,
        query: &str,
        variables: &Value,
        forced: bool,
        parse: impl FnOnce(&Value) -> Result<Parsed<Payload>, String>,
    ) -> Result<Parsed<Payload>, ReadError> {
        let reply = self.shared.transport.query(query, variables, forced).await;
        bump(&mut self.lock().counters.calls);
        let reply = reply?;
        let parsed = parse(&reply)?;
        let points = parsed.cost.unwrap_or(0);
        let counters = &mut self.lock().counters;
        counters.points = counters.points.saturating_add(points);
        if let (Some(left), Some(reset)) = (
            parsed.remaining,
            parsed.reset_at.as_deref().and_then(parse_utc),
        ) {
            self.shared.gate.note_points(left, reset);
        }
        Ok(parsed)
    }
}

/// What one `read` asks: the repo, the options, and any rate-limit hold.
struct ReadRequest<'a> {
    repo: &'a str,
    options: &'a ReadOptions,
    hold: Option<&'a Hold>,
}

/// What `read` found for each number.
#[derive(Default)]
struct Sorted {
    items: BTreeMap<u64, ItemRead>,
    wait: Vec<u64>,
    background: Vec<u64>,
}

/// What `read` does with one number.
enum Disposition {
    Skip,
    Wait,
    Fallback(ItemRead),
    Hit(ItemRead),
    Stale(ItemRead),
}

fn unique(numbers: &[u64]) -> Vec<u64> {
    let mut uniq: Vec<u64> = Vec::with_capacity(numbers.len());
    for number in numbers {
        if !uniq.contains(number) {
            uniq.push(*number);
        }
    }
    uniq
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Hit,
    Stale,
    Miss,
}
