//! The cache itself: the decisions of `Cache.get` in `src/server-cache.ts`, made synchronously at call time, then a
//! future that waits for the flight they chose.

use std::collections::{HashMap, VecDeque};
use std::fmt::{self, Display};
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use crate::clock::{Clock, SystemClock};
use crate::flight::Flight;
use crate::limiter::Limiter;
use crate::lock;

/// A failed fetch, as text: it is shared by every caller waiting on the same flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheError(pub String);

impl Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CacheError {}

/// Told of every failed fetch (key, message), including those whose caller gets a stale value instead.
pub type OnError = Arc<dyn Fn(&str, &str) + Send + Sync>;

#[derive(Clone)]
pub struct Options {
    /// Fetches running at once, across every key.
    pub max_in_flight: usize,
    /// Wait after a key's first failure; doubles per further failure.
    pub backoff_base_ms: i64,
    pub backoff_max_ms: i64,
    /// Entries kept; the oldest idle one goes first.
    pub max_entries: usize,
    pub clock: Arc<dyn Clock>,
    pub on_error: Option<OnError>,
}

impl fmt::Debug for Options {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("max_in_flight", &self.max_in_flight)
            .field("backoff_base_ms", &self.backoff_base_ms)
            .field("backoff_max_ms", &self.backoff_max_ms)
            .field("max_entries", &self.max_entries)
            .finish_non_exhaustive()
    }
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_in_flight: 4,
            backoff_base_ms: 15_000,
            backoff_max_ms: 5 * 60_000,
            max_entries: 2_000,
            clock: Arc::new(SystemClock),
            on_error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GetOptions {
    /// A value fetched less than this long ago is served as it is.
    pub ttl_ms: i64,
    /// An older value up to this age may be served while a refetch runs (with `swr`).
    pub stale_ms: i64,
    /// Serve a value fetched after this call, whatever the TTL and any fetch already running.
    pub force: bool,
    /// Return a stale value at once and refetch in the background instead of waiting.
    pub swr: bool,
    /// The caller knows the cached value is out of date (its file is gone): refetch, but share a fetch already running.
    pub expired: bool,
}

impl GetOptions {
    #[must_use]
    pub const fn new(ttl_ms: i64, stale_ms: i64) -> Self {
        Self {
            ttl_ms,
            stale_ms,
            force: false,
            swr: false,
            expired: false,
        }
    }

    #[must_use]
    pub const fn force(self) -> Self {
        Self {
            force: true,
            ..self
        }
    }

    #[must_use]
    pub const fn swr(self) -> Self {
        Self { swr: true, ..self }
    }

    #[must_use]
    pub const fn expired(self) -> Self {
        Self {
            expired: true,
            ..self
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Served {
    Hit,
    Stale,
    Fresh,
    Shared,
}

/// The refetch behind a stale value served with `swr`. It makes progress while polled, and so does any later call
/// for the key; spawn it to run it in the background. Dropping it is harmless.
pub struct Refresh(Pin<Box<dyn Future<Output = ()> + Send>>);

impl fmt::Debug for Refresh {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Refresh")
    }
}

impl Future for Refresh {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        self.0.as_mut().poll(cx)
    }
}

#[derive(Debug)]
pub struct Got<T> {
    pub value: T,
    pub served: Served,
    /// The last failure, when `value` is a stale one served after it.
    pub error: Option<String>,
    /// Set on a stale value served with `swr` while a refetch runs.
    pub refresh: Option<Refresh>,
}

/// What `Cache::get` resolves to.
pub type GetFuture<T> = Pin<Box<dyn Future<Output = Result<Got<T>, CacheError>> + Send>>;

struct Entry<T> {
    value: Option<T>,
    /// When the fetch that produced `value` started.
    at_ms: Option<i64>,
    failures: u32,
    retry_at_ms: i64,
    error: Option<String>,
    /// The last failure, kept after a success clears `error`.
    last_error: Option<String>,
    last_error_at_ms: Option<i64>,
    hits: usize,
    misses: usize,
    flight: Option<Flight<T>>,
    /// The fetch a forced call queued behind the running one.
    forced: Option<Flight<T>>,
}

impl<T> Entry<T> {
    const fn new() -> Self {
        Self {
            value: None,
            at_ms: None,
            failures: 0,
            retry_at_ms: 0,
            error: None,
            last_error: None,
            last_error_at_ms: None,
            hits: 0,
            misses: 0,
            flight: None,
            forced: None,
        }
    }
}

type SharedEntry<T> = Arc<Mutex<Entry<T>>>;

struct Entries<T> {
    by_key: HashMap<String, SharedEntry<T>>,
    /// Insertion order: eviction takes the oldest.
    order: VecDeque<String>,
}

struct Inner<T> {
    opts: Options,
    limiter: Arc<Limiter>,
    map: Mutex<Entries<T>>,
    hits: AtomicUsize,
    misses: AtomicUsize,
    shared: AtomicUsize,
    fetches: AtomicUsize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStats {
    pub at_ms: Option<i64>,
    pub hits: usize,
    pub misses: usize,
    pub in_flight: bool,
    pub failures: u32,
    pub error: Option<String>,
    pub last_error: Option<String>,
    pub last_error_at_ms: Option<i64>,
    pub retry_at_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stats {
    pub hits: usize,
    pub misses: usize,
    pub shared: usize,
    pub fetches: usize,
    pub in_flight: usize,
    pub queued: usize,
    /// In insertion order.
    pub keys: Vec<(String, KeyStats)>,
}

impl Stats {
    #[must_use]
    pub fn key(&self, key: &str) -> Option<&KeyStats> {
        self.keys
            .iter()
            .find(|(candidate, _)| candidate == key)
            .map(|(_, stats)| stats)
    }
}

type Fetch<T> = Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<T, String>> + Send>> + Send>;

/// Cloning shares the cache.
pub struct Cache<T> {
    inner: Arc<Inner<T>>,
}

impl<T> Clone for Cache<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> fmt::Debug for Cache<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cache")
            .field("opts", &self.inner.opts)
            .finish_non_exhaustive()
    }
}

fn ready<T: Send + 'static>(result: Result<Got<T>, CacheError>) -> GetFuture<T> {
    Box::pin(std::future::ready(result))
}

fn stale_or_throw<T: Clone>(entry: &Entry<T>, cause: String) -> Result<Got<T>, CacheError> {
    match &entry.value {
        None => Err(CacheError(cause)),
        Some(value) => Ok(Got {
            value: value.clone(),
            served: Served::Stale,
            error: Some(cause),
            refresh: None,
        }),
    }
}

impl<T: Clone + Send + 'static> Cache<T> {
    #[must_use]
    pub fn new(opts: Options) -> Self {
        let limiter = Limiter::new(opts.max_in_flight);

        Self {
            inner: Arc::new(Inner {
                opts,
                limiter,
                map: Mutex::new(Entries {
                    by_key: HashMap::new(),
                    order: VecDeque::new(),
                }),
                hits: AtomicUsize::new(0),
                misses: AtomicUsize::new(0),
                shared: AtomicUsize::new(0),
                fetches: AtomicUsize::new(0),
            }),
        }
    }

    fn now(&self) -> i64 {
        self.inner.opts.clock.now_ms()
    }

    /// The value held for `key` whatever its age, without fetching or counting a hit.
    #[must_use]
    pub fn peek(&self, key: &str) -> Option<T> {
        let cell = lock(&self.inner.map).by_key.get(key).cloned()?;
        lock(&cell).value.clone()
    }

    /// Make the value held for `key` count as old, so the next get fetches (honouring a pause and backoff) and a
    /// failed fetch still serves it as stale.
    pub fn expire(&self, key: &str) {
        let cell = lock(&self.inner.map).by_key.get(key).cloned();

        if let Some(cell) = cell {
            lock(&cell).at_ms = None;
        }
    }

    /// Whether any fetch is running or queued.
    #[must_use]
    pub fn busy(&self) -> bool {
        let (active, queued) = self.inner.limiter.counts();

        active > 0 || queued > 0
    }

    fn cell(&self, key: &str) -> SharedEntry<T> {
        let mut map = lock(&self.inner.map);

        if let Some(slot) = map.by_key.get(key) {
            return Arc::clone(slot);
        }
        let cell: SharedEntry<T> = Arc::new(Mutex::new(Entry::new()));
        map.by_key.insert(key.to_owned(), Arc::clone(&cell));
        map.order.push_back(key.to_owned());

        if map.by_key.len() > self.inner.opts.max_entries {
            let oldest = map.order.iter().position(|queued| {
                queued != key
                    && map
                        .by_key
                        .get(queued)
                        .is_some_and(|slot| lock(slot).flight.is_none())
            });

            if let Some(gone) = oldest.and_then(|index| map.order.remove(index)) {
                map.by_key.remove(&gone);
            }
        }

        cell
    }

    /// Serve `key` per `o`, running `fetch` when it must. The choice of what to do happens now, at the call; the
    /// returned future only waits. `fetch` starts when something first polls the flight it joins.
    pub fn get<F, Fut, E>(&self, key: &str, fetch: F, opts: GetOptions) -> GetFuture<T>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, E>> + Send + 'static,
        E: Display,
    {
        let fetch: Fetch<T> =
            Box::new(move || Box::pin(async move { fetch().await.map_err(|err| err.to_string()) }));
        let cell = self.cell(key);
        let now = self.now();

        if opts.force {
            return self.forced(&cell, key, fetch);
        }
        let mut err = lock(&cell);
        let age = err.at_ms.map(|at| now.saturating_sub(at));
        let usable = err.value.is_some() && age.is_some_and(|elapsed| elapsed < opts.stale_ms);
        let cached = if usable { err.value.clone() } else { None };

        if let Some(flight) = err.flight.clone() {
            self.inner.shared.fetch_add(1, Ordering::SeqCst);

            if let Some(value) = cached.filter(|_| opts.swr) {
                return ready(Ok(Got {
                    value,
                    served: Served::Stale,
                    error: None,
                    refresh: None,
                }));
            }
            drop(err);

            return Self::wait(&cell, &flight, Served::Shared);
        }

        if err.value.is_some() && age.is_some_and(|elapsed| elapsed < opts.ttl_ms) && !opts.expired
        {
            self.inner.hits.fetch_add(1, Ordering::SeqCst);
            err.hits = err.hits.saturating_add(1);

            return ready(
                err.value
                    .clone()
                    .map(|value| Got {
                        value,
                        served: Served::Hit,
                        error: None,
                        refresh: None,
                    })
                    .ok_or_else(|| CacheError(String::new())),
            );
        }

        if now < err.retry_at_ms {
            self.inner.hits.fetch_add(1, Ordering::SeqCst);
            err.hits = err.hits.saturating_add(1);
            let cause = err
                .error
                .clone()
                .unwrap_or_else(|| "backing off".to_owned());

            return ready(stale_or_throw(&err, cause));
        }
        self.inner.misses.fetch_add(1, Ordering::SeqCst);
        err.misses = err.misses.saturating_add(1);
        drop(err);
        let flight = self.start(key, &cell, fetch);

        if let Some(value) = cached.filter(|_| opts.swr) {
            let refresh = Refresh(Box::pin(async move {
                drop(flight.wait().await);
            }));

            return ready(Ok(Got {
                value,
                served: Served::Stale,
                error: None,
                refresh: Some(refresh),
            }));
        }

        Self::wait(&cell, &flight, Served::Fresh)
    }

    fn wait(cell: &SharedEntry<T>, flight: &Flight<T>, served: Served) -> GetFuture<T> {
        let cell = Arc::clone(cell);
        let waiting = flight.wait();

        Box::pin(async move {
            match waiting.await {
                Ok(value) => Ok(Got {
                    value,
                    served,
                    error: None,
                    refresh: None,
                }),
                Err(err) => stale_or_throw(&lock(&cell), err.0),
            }
        })
    }

    /// A fetch that starts after this call: the caller changed something (merged a PR) and must not be handed a fetch
    /// that began before it. Waits for a running fetch, then runs one more that every forced caller meanwhile shares.
    fn forced(&self, cell: &SharedEntry<T>, key: &str, fetch: Fetch<T>) -> GetFuture<T> {
        let mut entry = lock(cell);

        let next = if let Some(next) = entry.forced.clone() {
            self.inner.shared.fetch_add(1, Ordering::SeqCst);

            next
        } else {
            let running = entry.flight.clone();
            self.inner.misses.fetch_add(1, Ordering::SeqCst);
            entry.misses = entry.misses.saturating_add(1);

            let Some(running) = running else {
                drop(entry);
                let flight = self.start(key, cell, fetch);

                return Self::wait(cell, &flight, Served::Fresh);
            };
            let (cache, cell2, key) = (self.clone(), Arc::clone(cell), key.to_owned());
            let next = Flight::new(Box::pin(async move {
                drop(running.wait().await);
                lock(&cell2).forced = None;
                let flight = cache.start(&key, &cell2, fetch);

                flight.wait().await
            }));
            entry.forced = Some(next.clone());

            next
        };
        drop(entry);

        Self::wait(cell, &next, Served::Fresh)
    }

    #[must_use]
    pub fn stats(&self) -> Stats {
        let now = self.now();
        let keys = {
            let map = lock(&self.inner.map);
            map.order
                .iter()
                .filter_map(|key| map.by_key.get(key).map(|cell| (key, cell)))
                .map(|(key, cell)| (key.clone(), Self::key_stats(cell, now)))
                .collect()
        };
        let (in_flight, queued) = self.inner.limiter.counts();

        Stats {
            hits: self.inner.hits.load(Ordering::SeqCst),
            misses: self.inner.misses.load(Ordering::SeqCst),
            shared: self.inner.shared.load(Ordering::SeqCst),
            fetches: self.inner.fetches.load(Ordering::SeqCst),
            in_flight,
            queued,
            keys,
        }
    }

    fn key_stats(cell: &SharedEntry<T>, now: i64) -> KeyStats {
        let entry = lock(cell);
        KeyStats {
            at_ms: entry.at_ms,
            hits: entry.hits,
            misses: entry.misses,
            in_flight: entry.flight.is_some(),
            failures: entry.failures,
            error: entry.error.clone(),
            last_error: entry.last_error.clone(),
            last_error_at_ms: entry.last_error.as_ref().and(entry.last_error_at_ms),
            retry_at_ms: (entry.retry_at_ms > now).then_some(entry.retry_at_ms),
        }
    }

    /// Counts a failed fetch against `cell` and schedules the next retry with exponential backoff.
    fn record_failure(&self, cell: &SharedEntry<T>, key: &str, message: &str) {
        let now = self.now();
        let mut entry = lock(cell);
        entry.failures = entry.failures.saturating_add(1);
        entry.error = Some(message.to_owned());
        entry.last_error = Some(message.to_owned());
        entry.last_error_at_ms = Some(now);
        let opts = &self.inner.opts;
        let backoff = opts
            .backoff_base_ms
            .saturating_mul(1_i64 << entry.failures.saturating_sub(1).min(32))
            .min(opts.backoff_max_ms);
        entry.retry_at_ms = now.saturating_add(backoff);
        entry.flight = None;
        drop(entry);

        if let Some(on_error) = &opts.on_error {
            on_error(key, message);
        }
    }

    fn start(&self, key: &str, cell: &SharedEntry<T>, fetch: Fetch<T>) -> Flight<T> {
        let started_at_ms = self.now();
        self.inner.fetches.fetch_add(1, Ordering::SeqCst);
        let (cache, cell2, key) = (self.clone(), Arc::clone(cell), key.to_owned());
        let flight = Flight::new(Box::pin(async move {
            let permit = cache.inner.limiter.acquire().await;
            let fetched = fetch().await;
            drop(permit);

            match fetched {
                Ok(value) => {
                    let mut entry = lock(&cell2);
                    entry.value = Some(value.clone());
                    entry.at_ms = Some(started_at_ms);
                    entry.failures = 0;
                    entry.retry_at_ms = 0;
                    entry.error = None;
                    entry.flight = None;
                    drop(entry);

                    Ok(value)
                }
                Err(message) => {
                    cache.record_failure(&cell2, &key, &message);

                    Err(CacheError(message))
                }
            }
        }));
        lock(cell).flight = Some(flight.clone());

        flight
    }
}
