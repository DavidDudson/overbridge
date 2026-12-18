//! The watch tick's claim: which sidebar runs it, and that one tick runs at a time (`src/watch-trigger.ts`, `takeWatchLock`).

use ob_proto::state::State;

/// How often the watch tick runs, across every sidebar together.
pub const WATCH_TICK_MS: u64 = 60_000;

/// A sidebar's first poll takes a tick this soon after the last one, instead of waiting out [`WATCH_TICK_MS`].
pub const WATCH_STARTUP_MS: u64 = 10_000;

/// Whether a throttle stamped at `at` may run again at `now`: never stamped, an interval ago, or stamped further ahead than an interval.
#[must_use]
pub fn is_due(at: Option<u64>, now: u64, interval_ms: u64) -> bool {
    at.is_none_or(|at| {
        now.checked_sub(at).map_or_else(
            || at.saturating_sub(now) > interval_ms,
            |age| age >= interval_ms,
        )
    })
}

/// Take this interval's watch tick, so one sidebar runs it and the others skip. Run it under the state lock: it checks again
/// there, so a sidebar that lost the race to another one takes nothing.
pub fn claim_watch(state: &mut State, now: u64, interval_ms: u64) -> bool {
    if !is_due(state.watch_at, now, interval_ms) {
        return false;
    }
    state.watch_at = Some(now);
    true
}

/// Take the watch tick for `pid` unless a live process holds it, so a slow tick (a respawn's fetch) never overlaps the next.
pub fn take_single_flight(state: &mut State, pid: u64, alive: impl FnOnce(u64) -> bool) -> bool {
    if let Some(holder) = state.watch_pid.filter(|holder| *holder != pid)
        && alive(holder)
    {
        return false;
    }
    state.watch_pid = Some(pid);
    true
}

/// Free the watch tick `pid` holds.
pub fn release_watch(state: &mut State, pid: u64) {
    if state.watch_pid == Some(pid) {
        state.watch_pid = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use std::collections::BTreeMap;

    fn state() -> State {
        State {
            version: 1,
            workspaces: BTreeMap::new(),
            watching: None,
            watch_at: None,
            watch_pid: None,
            unwatched: None,
            watch_since: None,
            merge_sweep_at: None,
            review_dismissed: None,
            cleanups: None,
            nudges: None,
            main_fix: None,
            extra: ob_proto::Extra::new(),
        }
    }

    #[rstest]
    #[case::never_stamped(None, 100_000, true)]
    #[case::an_interval_ago(Some(40_000), 100_000, true)]
    #[case::just_under(Some(40_001), 100_000, false)]
    #[case::stamped_ahead_within_an_interval(Some(150_000), 100_000, false)]
    #[case::stamped_far_ahead(Some(160_001), 100_000, true)]
    fn due(#[case] at: Option<u64>, #[case] now: u64, #[case] want: bool) {
        assert_eq!(is_due(at, now, WATCH_TICK_MS), want);
    }

    #[test]
    fn one_sidebar_takes_each_interval() {
        let mut state = state();
        assert!(claim_watch(&mut state, 100_000, WATCH_TICK_MS));
        assert_eq!(state.watch_at, Some(100_000));
        assert!(!claim_watch(&mut state, 130_000, WATCH_TICK_MS));
        assert_eq!(state.watch_at, Some(100_000));
        assert!(claim_watch(&mut state, 160_000, WATCH_TICK_MS));
    }

    #[test]
    fn a_live_holder_keeps_the_tick() {
        let mut state = state();
        assert!(take_single_flight(&mut state, 10, |_| panic!(
            "no holder to ask"
        )));
        assert!(take_single_flight(&mut state, 10, |_| panic!(
            "own pid is not asked"
        )));
        assert!(!take_single_flight(&mut state, 11, |holder| holder == 10));
        assert_eq!(state.watch_pid, Some(10));
        assert!(take_single_flight(&mut state, 11, |_| false));
        assert_eq!(state.watch_pid, Some(11));
    }

    #[test]
    fn release_frees_only_its_own_pid() {
        let mut state = state();
        state.watch_pid = Some(10);
        release_watch(&mut state, 11);
        assert_eq!(state.watch_pid, Some(10));
        release_watch(&mut state, 10);
        assert_eq!(state.watch_pid, None);
    }
}
