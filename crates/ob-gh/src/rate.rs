//! GitHub rate-limit handling, ported from `src/rate-limit.ts`.
//!
//! A reply that reads as a rate limit pauses every call until GitHub's reset time: callers serve what they hold (stale)
//! instead of retrying into a limit that only gets longer. Pure: the clock is injected, the reset lookup is the caller's.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::time::clock_text;

/// Pause used until the reset time is known (or when it cannot be read).
pub const DEFAULT_PAUSE_MS: u64 = 5 * 60_000;
/// A reset closer than this is stretched.
pub const MIN_PAUSE_MS: u64 = 30_000;
/// A reset further than the longest window (an hour) is cut back.
pub const MAX_PAUSE_MS: u64 = 65 * 60_000;

/// Milliseconds since the epoch. Injected so tests move time by hand.
pub type Clock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The wall clock.
#[must_use]
pub fn system_clock() -> Clock {
    Arc::new(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    })
}

/// What GitHub prints for a primary or secondary limit, and GraphQL's error type for one.
const LIMITED: [&str; 4] = [
    "api rate limit",
    "secondary rate limit",
    "rate limit exceeded",
    "abuse detection",
];

/// Whether a failure's text reads as a rate limit (case-insensitive, `RATE_LIMITED` as a whole word).
#[must_use]
pub fn is_rate_limited(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if LIMITED.iter().any(|p| lower.contains(p)) {
        return true;
    }
    let bytes = lower.as_bytes();
    lower.match_indices("rate_limited").any(|(at, word)| {
        let before = at.checked_sub(1).and_then(|i| bytes.get(i));
        let after = bytes.get(at + word.len());
        !before.is_some_and(|b| is_word(*b)) && !after.is_some_and(|b| is_word(*b))
    })
}

const fn is_word(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Secondary and abuse limits apply to every GitHub API, whichever budget the call spent.
fn every_api(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("secondary rate limit") || lower.contains("abuse detection")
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
    /// A rate limit. `first` carries the time of the call that opened a new pause, for `apply_reset`; it is `None` when a
    /// pause was already on, which a late failure says nothing new about.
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
    /// The current pause came only from GraphQL's primary limit, so REST reads may go on.
    rest_open: bool,
    /// The last GraphQL points reading: remaining and when it resets.
    points: Option<(u64, u64)>,
}

/// Pauses GitHub calls after a rate-limit reply.
pub struct RateGate {
    clock: Clock,
    state: Mutex<State>,
}

impl std::fmt::Debug for RateGate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RateGate")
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
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    fn paused_text(s: &State) -> String {
        format!(
            "GitHub rate limit reached: gh calls paused until {}, showing cached data",
            clock_text(s.until_ms)
        )
    }

    /// Why GitHub calls are paused, worded for the pane's message row; `None` when they are not.
    #[must_use]
    pub fn message(&self) -> Option<String> {
        let s = self.lock();
        (self.now() < s.until_ms).then(|| Self::paused_text(&s))
    }

    /// Why REST reads are paused too; `None` when there is no pause or only GraphQL's budget ran out.
    #[must_use]
    pub fn rest_message(&self) -> Option<String> {
        let s = self.lock();
        (!s.rest_open && self.now() < s.until_ms).then(|| Self::paused_text(&s))
    }

    /// Whether a forced refresh (the user's `r`) may call GitHub now. Always, outside a pause. Inside one, the first
    /// only: it tells whether the limit is really still on, and if it is the failure moves nothing, so holding `r`
    /// cannot keep calling into the limit.
    #[must_use]
    pub fn allow_forced(&self) -> bool {
        let mut s = self.lock();
        if self.now() >= s.until_ms {
            return true;
        }
        if s.forced_in == s.trips {
            return false;
        }
        s.forced_in = s.trips;
        true
    }

    /// Look at a failure's text. A rate-limit reply pauses calls (never shortening a longer pause); the pause is the
    /// default at first and moves to the real reset once the caller reads it and calls `apply_reset`.
    pub fn observe(&self, text: &str, budget: RateBudget) -> Observed {
        if !is_rate_limited(text) {
            return Observed::Clear;
        }
        let mut s = self.lock();
        let now = self.now();
        let graphql_only = budget == RateBudget::GraphQl && !every_api(text);
        if now < s.until_ms {
            s.rest_open = s.rest_open && graphql_only;
            return Observed::Limited { first: None };
        }
        s.rest_open = graphql_only;
        s.trips += 1;
        s.until_ms = now + DEFAULT_PAUSE_MS;
        tracing::warn!(until_ms = s.until_ms, "GitHub rate limit hit: pausing");
        Observed::Limited { first: Some(now) }
    }

    /// Move the pause begun at `began` to GitHub's real reset, kept between `MIN_PAUSE_MS` and `MAX_PAUSE_MS` from then.
    pub fn apply_reset(&self, began: u64, reset_ms: u64) {
        let mut s = self.lock();
        s.until_ms = reset_ms.max(began + MIN_PAUSE_MS).min(began + MAX_PAUSE_MS);
        tracing::info!(until_ms = s.until_ms, "GitHub rate limit reset read");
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

    /// The reason to hold calls back, or `None`. Hard while paused; soft when fewer than `low_remaining` points are left
    /// before their reset.
    #[must_use]
    pub fn hold(&self, low_remaining: u64) -> Option<Hold> {
        let s = self.lock();
        let now = self.now();
        if now < s.until_ms {
            return Some(Hold {
                reason: Self::paused_text(&s),
                hard: true,
            });
        }
        s.points
            .filter(|&(left, reset)| left < low_remaining && reset > now)
            .map(|(left, reset)| Hold {
                reason: format!(
                    "GitHub rate limit nearly spent ({left} points left until {}): serving the cache",
                    clock_text(reset)
                ),
                hard: false,
            })
    }

    /// The gate's state.
    #[must_use]
    pub fn stats(&self) -> RateStats {
        let message = self.message();
        let s = self.lock();
        RateStats {
            paused: message.is_some(),
            until_ms: message.is_some().then_some(s.until_ms),
            trips: s.trips,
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

    fn gate_at(t: &Arc<AtomicU64>) -> RateGate {
        let t = Arc::clone(t);
        RateGate::new(Arc::new(move || t.load(Ordering::SeqCst)))
    }

    fn clock() -> Arc<AtomicU64> {
        Arc::new(AtomicU64::new(T0))
    }

    #[rstest]
    #[case("API rate limit exceeded for user ID 1", true)]
    #[case("You have exceeded a secondary rate limit", true)]
    #[case("{\"errors\":[{\"type\":\"RATE_LIMITED\"}]}", true)]
    #[case("abuse detection mechanism", true)]
    #[case("NOT_RATE_LIMITED_AT_ALL", false)]
    #[case("rate_limited_x", false)]
    #[case("Not Found", false)]
    #[case("", false)]
    fn reads_limits(#[case] text: &str, #[case] limited: bool) {
        assert_eq!(is_rate_limited(text), limited);
    }

    #[test]
    fn pauses_then_resumes() {
        let t = clock();
        let g = gate_at(&t);
        assert_eq!(g.message(), None);
        assert_eq!(
            g.observe("API rate limit exceeded", RateBudget::GraphQl),
            Observed::Limited { first: Some(T0) }
        );
        assert_eq!(g.stats().until_ms, Some(T0 + DEFAULT_PAUSE_MS));
        t.store(T0 + DEFAULT_PAUSE_MS, Ordering::SeqCst);
        assert_eq!(g.message(), None);
        assert_eq!(g.stats().trips, 1);
    }

    #[test]
    fn ignores_other_failures() {
        let g = gate_at(&clock());
        assert_eq!(g.observe("boom", RateBudget::Unknown), Observed::Clear);
        assert_eq!(g.stats().trips, 0);
    }

    #[test]
    fn late_failure_does_not_restart_pause() {
        let t = clock();
        let g = gate_at(&t);
        g.observe("API rate limit exceeded", RateBudget::GraphQl);
        t.store(T0 + 1000, Ordering::SeqCst);
        assert_eq!(
            g.observe("API rate limit exceeded", RateBudget::GraphQl),
            Observed::Limited { first: None }
        );
        assert_eq!(g.stats().trips, 1);
        assert_eq!(g.stats().until_ms, Some(T0 + DEFAULT_PAUSE_MS));
    }

    #[rstest]
    #[case(T0 + 10_000, T0 + MIN_PAUSE_MS)]
    #[case(T0 + 10 * 60_000, T0 + 10 * 60_000)]
    #[case(T0 + 3 * 3_600_000, T0 + MAX_PAUSE_MS)]
    fn reset_is_clamped(#[case] reset: u64, #[case] until: u64) {
        let g = gate_at(&clock());
        g.observe("API rate limit exceeded", RateBudget::GraphQl);
        g.apply_reset(T0, reset);
        assert_eq!(g.stats().until_ms, Some(until));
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
        let g = gate_at(&clock());
        g.observe(text, budget);
        assert_eq!(g.rest_message().is_some(), rest_paused);
        assert!(g.message().is_some());
    }

    #[test]
    fn a_rest_limit_during_a_graphql_pause_closes_rest() {
        let g = gate_at(&clock());
        g.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert_eq!(g.rest_message(), None);
        g.observe("API rate limit exceeded", RateBudget::Core);
        assert!(g.rest_message().is_some());
    }

    #[test]
    fn forced_refresh_passes_once_per_pause() {
        let g = gate_at(&clock());
        assert!(g.allow_forced());
        g.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert!(g.allow_forced());
        assert!(!g.allow_forced());
    }

    #[test]
    fn holds_hard_when_paused_and_soft_when_points_are_low() {
        let t = clock();
        let g = gate_at(&t);
        assert_eq!(g.hold(300), None);
        g.note_points(299, T0 + 60_000);
        let soft = g.hold(300);
        assert_eq!(soft.as_ref().map(|h| h.hard), Some(false));
        assert!(soft.is_some_and(|h| h.reason.contains("299 points left")));
        g.note_points(300, T0 + 60_000);
        assert_eq!(g.hold(300), None);
        g.note_points(5, T0 - 1);
        assert_eq!(g.hold(300), None);
        g.observe("API rate limit exceeded", RateBudget::GraphQl);
        assert_eq!(g.hold(300).map(|h| h.hard), Some(true));
    }
}
