//! The decisions that bound the servers, with no process and no clock in sight.
//!
//! Time is a [`Duration`] since an epoch the caller picks (the daemon's start), so every rule is a pure function of its
//! inputs: when a crashed server is tried again, when a quiet one is stopped, and which one makes room for a new one.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::time::Duration;

use crate::config::{OnFull, Restart};

/// A server is one language in one project root. Two worktrees of a repo are two keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    /// The project root the server was started in.
    pub root: PathBuf,
    /// The language name from the config's server list.
    pub lang: String,
}

/// What to do about a crash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retry {
    /// Start it again once this long has passed.
    After(Duration),
    /// Too many crashes inside the window: stay failed and answer "unavailable".
    GiveUp,
}

/// Counts the crashes of one server and answers with a growing wait, then gives up.
#[derive(Debug, Clone)]
pub struct Supervisor {
    policy: Restart,
    crashes: VecDeque<Duration>,
}

impl Supervisor {
    /// A server that has not crashed yet.
    #[must_use]
    pub const fn new(policy: Restart) -> Self {
        Self {
            policy,
            crashes: VecDeque::new(),
        }
    }

    /// Record a crash at `now` and say what follows.
    pub fn record_crash(&mut self, now: Duration) -> Retry {
        let window = to_std(self.policy.window);
        while self
            .crashes
            .front()
            .is_some_and(|crash| now.saturating_sub(*crash) > window)
        {
            self.crashes.pop_front();
        }
        self.crashes.push_back(now);

        let count = u32::try_from(self.crashes.len()).unwrap_or(u32::MAX);
        if count >= self.policy.give_up_after {
            return Retry::GiveUp;
        }
        let doublings = count.saturating_sub(1).min(16);
        let wait = to_std(self.policy.backoff)
            .saturating_mul(1_u32 << doublings)
            .min(to_std(self.policy.backoff_max));

        Retry::After(wait)
    }
}

fn to_std(value: ob_units::Duration) -> Duration {
    Duration::from_millis(u64::from(value.millis()))
}

/// What the admission rule sees of a running server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Which server.
    pub key: Key,
    /// When it last answered a query.
    pub last_used: Duration,
    /// Whether a query is in flight; such a server is never evicted.
    pub busy: bool,
}

/// Whether a new server may start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// There is room.
    Admit,
    /// There is room once this least recently used idle server is stopped.
    Evict(Key),
    /// Every server is busy: refuse the start.
    Full,
}

/// Room for one more server, given the running ones, the cap and what to do at it.
///
/// At the cap, `OnFull::Refuse` never touches a running server: the new one is turned away.
#[must_use]
pub fn admit(running: &[Candidate], max_servers: usize, on_full: OnFull) -> Admission {
    if running.len() < max_servers {
        return Admission::Admit;
    }
    if on_full == OnFull::Refuse {
        return Admission::Full;
    }

    running
        .iter()
        .filter(|candidate| !candidate.busy)
        .min_by_key(|candidate| candidate.last_used)
        .map_or(Admission::Full, |candidate| {
            Admission::Evict(candidate.key.clone())
        })
}

/// Whether a server unused since `last_used` has been quiet for `timeout`.
#[must_use]
pub fn is_idle(last_used: Duration, now: Duration, timeout: Duration) -> bool {
    now.saturating_sub(last_used) >= timeout
}

/// One workspace's build folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// The workspace the folder belongs to.
    pub ws: String,
    /// What it holds.
    pub bytes: u64,
    /// How long since anything in it changed.
    pub age: Duration,
    /// Whether a server is using it now; such a folder is never chosen.
    pub in_use: bool,
}

/// The folders to delete, quietest first, until the rest fit `budget`.
#[must_use]
pub fn over_budget(folders: &[Folder], budget: u64) -> Vec<String> {
    let mut total: u64 = folders.iter().map(|folder| folder.bytes).sum();
    let mut candidates: Vec<&Folder> = folders.iter().filter(|folder| !folder.in_use).collect();
    candidates.sort_by_key(|folder| std::cmp::Reverse(folder.age));
    let mut chosen = Vec::new();

    for folder in candidates {
        if total <= budget {
            break;
        }
        total = total.saturating_sub(folder.bytes);
        chosen.push(folder.ws.clone());
    }

    chosen
}

#[cfg(test)]
mod tests {
    use ob_units::Millis;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn secs(count: u64) -> Duration {
        Duration::from_secs(count)
    }

    fn policy() -> Restart {
        Restart {
            backoff: ob_units::Duration::from(Millis::from(2_000)),
            backoff_max: ob_units::Duration::from(Millis::from(5_000)),
            give_up_after: 4,
            window: ob_units::Duration::from(Millis::from(60_000)),
        }
    }

    fn key(name: &str) -> Key {
        Key {
            root: PathBuf::from(name),
            lang: "rust".into(),
        }
    }

    #[test]
    fn crashes_back_off_to_a_cap_and_then_give_up() {
        let mut supervisor = Supervisor::new(policy());

        assert_eq!(supervisor.record_crash(secs(0)), Retry::After(secs(2)));
        assert_eq!(supervisor.record_crash(secs(1)), Retry::After(secs(4)));
        assert_eq!(supervisor.record_crash(secs(2)), Retry::After(secs(5)));
        assert_eq!(supervisor.record_crash(secs(3)), Retry::GiveUp);
    }

    #[test]
    fn old_crashes_leave_the_window() {
        let mut supervisor = Supervisor::new(policy());
        supervisor.record_crash(secs(0));
        supervisor.record_crash(secs(1));
        supervisor.record_crash(secs(2));

        assert_eq!(supervisor.record_crash(secs(500)), Retry::After(secs(2)));
    }

    #[rstest]
    #[case::room(vec![("a", 5, false)], 2, OnFull::Refuse, Admission::Admit)]
    #[case::refuse_turns_the_new_one_away(
        vec![("a", 9, false), ("b", 3, false)], 2, OnFull::Refuse, Admission::Full)]
    #[case::evicts_the_least_recent_idle(
        vec![("a", 9, false), ("b", 3, false), ("c", 5, false)], 3, OnFull::EvictIdle, Admission::Evict(key("b")))]
    #[case::never_evicts_busy(
        vec![("a", 9, false), ("b", 3, true)], 2, OnFull::EvictIdle, Admission::Evict(key("a")))]
    #[case::all_busy(vec![("a", 9, true), ("b", 3, true)], 2, OnFull::EvictIdle, Admission::Full)]
    fn admission(
        #[case] running: Vec<(&str, u64, bool)>,
        #[case] max: usize,
        #[case] on_full: OnFull,
        #[case] want: Admission,
    ) {
        let running: Vec<Candidate> = running
            .into_iter()
            .map(|(name, used, busy)| Candidate {
                key: key(name),
                last_used: secs(used),
                busy,
            })
            .collect();

        assert_eq!(admit(&running, max, on_full), want);
    }

    fn folder(ws: &str, bytes: u64, age: u64, in_use: bool) -> Folder {
        Folder {
            ws: ws.into(),
            bytes,
            age: secs(age),
            in_use,
        }
    }

    #[rstest]
    #[case::fits(vec![folder("a", 5, 1, false)], 10, vec![])]
    #[case::oldest_first(
        vec![folder("a", 6, 1, false), folder("b", 6, 9, false), folder("c", 6, 5, false)], 12, vec!["b"])]
    #[case::skips_in_use(
        vec![folder("a", 6, 9, true), folder("b", 6, 1, false)], 6, vec!["b"])]
    #[case::keeps_going_until_it_fits(
        vec![folder("a", 6, 3, false), folder("b", 6, 9, false), folder("c", 6, 5, false)], 6, vec!["b", "c"])]
    fn the_disk_budget_deletes_the_quietest_first(
        #[case] folders: Vec<Folder>,
        #[case] budget: u64,
        #[case] want: Vec<&str>,
    ) {
        assert_eq!(over_budget(&folders, budget), want);
    }

    #[test]
    fn idle_starts_at_the_timeout() {
        assert!(!is_idle(secs(10), secs(69), secs(60)));
        assert!(is_idle(secs(10), secs(70), secs(60)));
    }
}
