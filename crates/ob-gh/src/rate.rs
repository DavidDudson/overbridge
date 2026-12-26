//! GitHub rate limits: a rate-limit reply pauses every call until GitHub's reset; callers serve what they hold
//! (stale), as retrying only lengthens the limit.
//!
//! Clock injected, reset lookup is the caller's. The one file it touches is the marker processes share a pause through.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use ob_meter::gh::{Limit, is_every_api, read_limit, write_limit};

use crate::is_rate_limited;
use crate::time::clock_text;

/// Pause used until the reset time is known (or when it cannot be read).
pub(crate) const DEFAULT_PAUSE_MS: u64 = 5 * 60_000;
/// A reset closer than this is stretched.
pub(crate) const MIN_PAUSE_MS: u64 = 30_000;
/// A reset further than the longest window (an hour) is cut back.
pub(crate) const MAX_PAUSE_MS: u64 = 65 * 60_000;

/// Milliseconds since the epoch. Injected so tests move time by hand.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The wall clock.
#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| {
                u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
            })
    })
}

/// Which budget a call that hit a limit spent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RateBudget {
    /// GraphQL's points.
    GraphQl,
    /// REST's core requests.
    Core,
    /// One the caller cannot tell.
    Unknown,
}

/// Why calls are held back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hold {
    /// Worded for a pane's message row.
    pub reason: String,
    /// A rate-limit pause, where nothing is read; otherwise too few points are left, where only a cache miss is.
    pub hard: bool,
}

/// What `observe` made of a failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observed {
    /// Not a rate limit.
    Clear,
    /// A rate limit. `first` is the time of the call that opened a new pause, for `apply_reset`; `None` when a pause
    /// was already on, as a late failure says nothing new.
    Limited {
        /// When the new pause began (ms since the epoch).
        first: Option<u64>,
    },
}

/// The gate's state for a pane or `stats` reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateStats {
    /// Whether calls are paused.
    pub paused: bool,
    /// When the pause ends (ms since the epoch).
    pub until_ms: Option<u64>,
    /// Times the limit was hit since the server started.
    pub trips: u64,
    /// Why, while paused.
    pub message: Option<String>,
}

#[derive(Debug, Default)]
struct State {
    until_ms: u64,
    trips: u64,
    /// The pause (its trip number) a forced refresh has already been let through.
    forced_in: u64,
    /// When the pause on every API ends; REST reads may go on from then, GraphQL's only at `until_ms`.
    rest_until_ms: u64,
    /// The last GraphQL points reading: remaining and when it resets.
    points: Option<(u64, u64)>,
    /// The latest pause ends taken from or written to the marker.
    heard: Limit,
}

/// Pauses GitHub calls after a rate-limit reply.
pub struct RateGate {
    clock: Clock,
    state: Mutex<State>,
    marker: Option<PathBuf>,
}

impl std::fmt::Debug for RateGate {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("RateGate")
            .field("state", &self.lock())
            .finish()
    }
}

impl RateGate {
    /// A gate reading time from `clock`.
    #[must_use]
    pub fn new(clock: Clock) -> Self {
        Self {
            clock,
            state: Mutex::new(State::default()),
            marker: None,
        }
    }

    /// A system-clock gate sharing the marker of the meta folder this process was started for, when it has one.
    #[must_use]
    pub fn for_process(clock: Clock) -> Self {
        match ob_meter::gh::marker() {
            Some(marker) => Self::new(clock).with_marker(marker.to_owned()),
            None => Self::new(clock),
        }
    }

    /// The gate also pauses on a limit another process recorded at `marker`, and records its own there.
    #[must_use]
    pub fn with_marker(mut self, marker: PathBuf) -> Self {
        self.marker = Some(marker);
        self
    }

    /// The state, with any newer limit from the marker taken in. The file is read before the lock is taken.
    fn synced(&self) -> MutexGuard<'_, State> {
        let limit = self.marker.as_deref().and_then(read_limit);
        let mut state = self.lock();
        let Some(limit) = limit else {
            return state;
        };
        let now = self.now();
        let news = |end: u64, heard: u64| if end > heard && end > now { end } else { 0 };
        let all = news(limit.all_until_ms, state.heard.all_until_ms);
        let until = news(limit.graphql_until_ms, state.heard.graphql_until_ms).max(all);
        if until == 0 {
            return state;
        }
        state.heard = Self::latest(state.heard, limit);
        if now >= state.until_ms {
            state.trips = state.trips.saturating_add(1);
            tracing::warn!(
                until_ms = until,
                "another process hit a GitHub rate limit: pausing"
            );
        }
        state.rest_until_ms = state.rest_until_ms.max(all);
        state.until_ms = state.until_ms.max(until);
        state
    }

    fn latest(one: Limit, other: Limit) -> Limit {
        Limit {
            graphql_until_ms: one.graphql_until_ms.max(other.graphql_until_ms),
            all_until_ms: one.all_until_ms.max(other.all_until_ms),
        }
    }

    /// The current pause as a marker entry, noted as already heard.
    fn mark(state: &mut State) -> Limit {
        let limit = Limit {
            graphql_until_ms: state.until_ms,
            all_until_ms: state.rest_until_ms,
        };
        state.heard = Self::latest(state.heard, limit);
        limit
    }

    /// Writes the marker; call it without the lock.
    fn share(&self, limit: Limit) {
        let Some(path) = self.marker.as_deref() else {
            return;
        };
        if let Err(err) = write_limit(path, limit) {
            tracing::warn!("could not record the rate limit for other processes: {err}");
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    fn paused_text(until_ms: u64) -> String {
        format!(
            "GitHub rate limit reached. gh calls are paused until {}. Showing cached data",
            clock_text(until_ms)
        )
    }

    /// Why GitHub calls are paused, worded for the pane's message row; `None` when they are not.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        let state = self.synced();
        (self.now() < state.until_ms).then(|| Self::paused_text(state.until_ms))
    }

    /// Why REST reads are paused too; `None` when there is no pause or only GraphQL's budget ran out.
    #[must_use]
    pub fn rest_message(&self) -> Option<String> {
        let state = self.synced();
        (self.now() < state.rest_until_ms).then(|| Self::paused_text(state.rest_until_ms))
    }

    /// Whether a forced refresh (the user's `r`) may call GitHub now. In a pause only the first, to test the limit;
    /// its failure moves nothing, so holding `r` cannot keep calling into the limit.
    #[must_use]
    pub fn allow_forced(&self) -> bool {
        let mut state = self.synced();
        if self.now() >= state.until_ms {
            return true;
        }
        if state.forced_in == state.trips {
            return false;
        }
        state.forced_in = state.trips;
        true
    }

    /// A rate-limit text pauses calls (never shortening a longer pause), for the default length until the caller
    /// reads the real reset and calls `apply_reset`.
    pub fn observe(&self, text: &str, budget: RateBudget) -> Observed {
        if !is_rate_limited(text) {
            return Observed::Clear;
        }
        let mut state = self.synced();
        let now = self.now();
        let graphql_only = budget == RateBudget::GraphQl && !is_every_api(text);
        if now < state.until_ms {
            // a repeat hit moves nothing; only a first limit on every API adds its own pause
            let limit = (!graphql_only && now >= state.rest_until_ms).then(|| {
                state.rest_until_ms = now.saturating_add(DEFAULT_PAUSE_MS);
                state.until_ms = state.until_ms.max(state.rest_until_ms);
                Self::mark(&mut state)
            });
            drop(state);
            if let Some(limit) = limit {
                self.share(limit);
            }
            return Observed::Limited { first: None };
        }
        state.trips = state.trips.saturating_add(1);
        state.until_ms = now.saturating_add(DEFAULT_PAUSE_MS);
        state.rest_until_ms = if graphql_only { 0 } else { state.until_ms };
        tracing::warn!(until_ms = state.until_ms, "GitHub rate limit hit: pausing");
        let limit = Self::mark(&mut state);
        drop(state);
        self.share(limit);
        Observed::Limited { first: Some(now) }
    }

    /// Move the pause begun at `began` to GitHub's real reset, kept between `MIN_PAUSE_MS` and `MAX_PAUSE_MS` from then.
    pub fn apply_reset(&self, began: u64, reset_ms: u64) {
        let mut state = self.lock();
        let reset = reset_ms
            .max(began.saturating_add(MIN_PAUSE_MS))
            .min(began.saturating_add(MAX_PAUSE_MS));
        // a limit on every API met after `began` keeps its own end
        if state.rest_until_ms == began.saturating_add(DEFAULT_PAUSE_MS) {
            state.rest_until_ms = reset;
        }
        state.until_ms = reset.max(state.rest_until_ms);
        tracing::info!(until_ms = state.until_ms, "GitHub rate limit reset read");
        let limit = Self::mark(&mut state);
        drop(state);
        self.share(limit);
    }

    /// Record the GraphQL points GitHub says are left and when they come back.
    pub fn note_points(&self, remaining: u64, reset_ms: u64) {
        self.lock().points = Some((remaining, reset_ms));
    }

    /// The last GraphQL points reading: points left, and when they come back (ms since the epoch).
    #[must_use]
    pub fn points(&self) -> Option<(u64, u64)> {
        self.lock().points
    }

    /// Reason to hold calls back: hard while paused, soft below `low_remaining` points before their reset.
    #[must_use]
    pub fn hold(&self, low_remaining: u64) -> Option<Hold> {
        let state = self.synced();
        let now = self.now();
        if now < state.until_ms {
            return Some(Hold {
                reason: Self::paused_text(state.until_ms),
                hard: true,
            });
        }
        state.points
            .filter(|&(left, reset)| left < low_remaining && reset > now)
            .map(|(left, reset)| Hold {
                reason: format!(
                    "GitHub rate limit nearly spent ({left} points left until {}). Serving the cache",
                    clock_text(reset)
                ),
                hard: false,
            })
    }

    /// The gate's state.
    #[must_use]
    pub fn stats(&self) -> RateStats {
        let message = self.message();
        let state = self.lock();
        RateStats {
            paused: message.is_some(),
            until_ms: message.is_some().then_some(state.until_ms),
            trips: state.trips,
            message,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const T0: u64 = 1_000_000_000;

    fn gate_at(clock: &Arc<AtomicU64>) -> RateGate {
        let clock = Arc::clone(clock);
        RateGate::new(Arc::new(move || clock.load(Ordering::SeqCst)))
    }

    fn clock() -> Arc<AtomicU64> {
        Arc::new(AtomicU64::new(T0))
    }

    #[test]
    fn pauses_then_resumes() {
        let now = clock();
        let rate_gate = gate_at(&now);
        assert_eq!(rate_gate.message(), None);
        assert_eq!(
            rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl),
            Observed::Limited { first: Some(T0) }
        );
        assert_eq!(rate_gate.stats().until_ms, Some(T0 + DEFAULT_PAUSE_MS));
        now.store(T0 + DEFAULT_PAUSE_MS, Ordering::SeqCst);
        assert_eq!(rate_gate.message(), None);
        assert_eq!(rate_gate.stats().trips, 1);
    }

    #[test]
    fn ignores_other_failures() {
        let rate_gate = gate_at(&clock());
        assert_eq!(
            rate_gate.observe("boom", RateBudget::Unknown),
            Observed::Clear
        );
        assert_eq!(rate_gate.stats().trips, 0);
    }

    #[test]
    fn late_failure_does_not_restart_pause() {
        let now = clock();
        let rate_gate = gate_at(&now);
        rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl);
        now.store(T0 + 1000, Ordering::SeqCst);
        assert_eq!(
            rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl),
            Observed::Limited { first: None }
        );
        assert_eq!(rate_gate.stats().trips, 1);
        assert_eq!(rate_gate.stats().until_ms, Some(T0 + DEFAULT_PAUSE_MS));
    }

    #[rstest]
    #[case(T0 + 10_000, T0 + MIN_PAUSE_MS)]
    #[case(T0 + 10 * 60_000, T0 + 10 * 60_000)]
    #[case(T0 + 3 * 3_600_000, T0 + MAX_PAUSE_MS)]
    fn reset_is_clamped(#[case] reset: u64, #[case] until: u64) {
        let rate_gate = gate_at(&clock());
        rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl);
        rate_gate.apply_reset(T0, reset);
        assert_eq!(rate_gate.stats().until_ms, Some(until));
    }

    #[rstest]
    #[case("API rate limit exceeded", RateBudget::GraphQl, false)]
    #[case("API rate limit exceeded", RateBudget::Core, true)]
    #[case("API rate limit exceeded", RateBudget::Unknown, true)]
    #[case("secondary rate limit", RateBudget::GraphQl, true)]
    fn rest_stays_open_only_for_a_graphql_primary_limit(
        #[case] text: &str,
        #[case] budget: RateBudget,
        #[case] rest_paused: bool,
    ) {
        let rate_gate = gate_at(&clock());
        rate_gate.observe(text, budget);
        assert_eq!(rate_gate.rest_message().is_some(), rest_paused);
        assert!(rate_gate.message().is_some());
    }

    #[test]
    fn a_rest_limit_during_a_graphql_pause_closes_rest() {
        let rate_gate = gate_at(&clock());
        rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert_eq!(rate_gate.rest_message(), None);
        rate_gate.observe("API rate limit exceeded", RateBudget::Core);
        assert!(rate_gate.rest_message().is_some());
    }

    #[test]
    fn forced_refresh_passes_once_per_pause() {
        let rate_gate = gate_at(&clock());
        assert!(rate_gate.allow_forced());
        rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert!(rate_gate.allow_forced());
        assert!(!rate_gate.allow_forced());
    }

    #[test]
    fn holds_hard_when_paused_and_soft_when_points_are_low() {
        let now = clock();
        let rate_gate = gate_at(&now);
        assert_eq!(rate_gate.hold(300), None);
        rate_gate.note_points(299, T0 + 60_000);
        let soft = rate_gate.hold(300);
        assert_eq!(soft.as_ref().map(|hold| hold.hard), Some(false));
        assert!(soft.is_some_and(|hold| hold.reason.contains("299 points left")));
        rate_gate.note_points(300, T0 + 60_000);
        assert_eq!(rate_gate.hold(300), None);
        rate_gate.note_points(5, T0 - 1);
        assert_eq!(rate_gate.hold(300), None);
        rate_gate.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert_eq!(rate_gate.hold(300).map(|hold| hold.hard), Some(true));
    }

    #[test]
    fn a_limit_on_every_api_during_a_graphql_pause_holds_rest_only_as_long_as_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gh-limit");
        let now = clock();
        let writer = gate_at(&now).with_marker(path.clone());
        let reader = gate_at(&now).with_marker(path);
        writer.observe("API rate limit exceeded", RateBudget::GraphQl);
        writer.apply_reset(T0, T0 + MAX_PAUSE_MS);
        assert_eq!(reader.rest_message(), None);
        writer.observe("secondary rate limit", RateBudget::Core);
        assert!(reader.rest_message().is_some());
        now.store(T0 + DEFAULT_PAUSE_MS, Ordering::SeqCst);
        assert_eq!(reader.rest_message(), None);
        assert!(reader.message().is_some());
    }

    #[test]
    fn a_later_reset_reaches_the_other_processes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gh-limit");
        let now = clock();
        let writer = gate_at(&now).with_marker(path.clone());
        let reader = gate_at(&now).with_marker(path);
        writer.observe("API rate limit exceeded", RateBudget::GraphQl);
        writer.apply_reset(T0, T0 + MAX_PAUSE_MS);
        now.store(T0 + DEFAULT_PAUSE_MS, Ordering::SeqCst);
        assert!(reader.message().is_some());
    }

    #[test]
    fn a_limit_another_process_met_pauses_until_it_ages_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gh-limit");
        let now = clock();
        let writer = gate_at(&now).with_marker(path.clone());
        let reader = gate_at(&now).with_marker(path);
        assert_eq!(reader.message(), None);
        writer.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert!(reader.message().is_some());
        assert_eq!(reader.rest_message(), None);
        reader.apply_reset(T0, T0 + MIN_PAUSE_MS);
        now.store(T0 + MIN_PAUSE_MS, Ordering::SeqCst);
        assert_eq!(reader.message(), None);
        assert_eq!(reader.stats().trips, 1);
    }
}
