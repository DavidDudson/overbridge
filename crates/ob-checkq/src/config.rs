//! The `checkq:` config section: the check queue's cache, output, history and scope tunables.
//!
//! Each default is a literal equal to the constant it replaces; `defaults_are_the_old_constants`
//! pins both until a consumer reads this section. Existing `check-queue:` keys (parallelism, waits, stalls) keep their block and are not repeated here.

use std::collections::BTreeMap;

use ob_section::{Reload, Scope, Section};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Check queue tunables beyond the `check-queue:` block.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct CheckqSection {
    /// What a check remembers between runs: passes and replayed failures.
    pub cache: Cache,
    /// How much of a run's output is kept.
    pub output: Output,
    /// Run-time history used to estimate how long a check takes.
    pub history: History,
    /// When a quick check skips the queue and how the load gate settles.
    pub queue: Queue,
}

/// The pass and failure caches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Cache {
    /// Passes kept per store; the oldest are dropped past this.
    pub kept_passes: u32,
    /// How long a failure is replayed instead of rerun.
    pub failure_max_age: Duration,
    /// How long a failed test run is replayed (shorter: tests are more often flaky).
    pub test_failure_max_age: Duration,
    /// Output fragments (matched without regard to case) that mark a failure as environmental, so it is never replayed.
    pub network_failure_patterns: Vec<String>,
}

/// Captured output limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Output {
    /// Lines of a failed run's tail shown and stored.
    pub tail_lines: u32,
    /// Characters of that tail, at most.
    pub tail_chars: u32,
    /// Bytes of a captured run kept for `--capture`.
    pub keep_size: ByteSize,
}

/// The run-time history.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct History {
    /// Run times kept per repo and exact command.
    pub kept_runs: u32,
}

/// Gate timing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct Queue {
    /// How long the 1-minute load average takes to show a new run.
    pub load_settle: Duration,
    /// Passing runs of the exact command a queue skip needs.
    pub skip_min_runs: u32,
}

impl Default for Cache {
    fn default() -> Self {
        Self {
            kept_passes: 500,
            failure_max_age: Duration::from(Millis::from(600_000)),
            test_failure_max_age: Duration::from(Millis::from(120_000)),
            network_failure_patterns: [
                "ECONNREFUSED",
                "ECONNRESET",
                "ETIMEDOUT",
                "ENOTFOUND",
                "EAI_AGAIN",
                "ENETUNREACH",
                "EHOSTUNREACH",
                "ERR_SOCKET_TIMEOUT",
                "socket hang up",
                "FetchError",
                "getaddrinfo",
                "could not resolve host",
                "network is unreachable",
                "connection (?:refused|reset|timed out)",
                "TLS handshake timeout",
            ]
            .map(str::to_owned)
            .to_vec(),
        }
    }
}

impl Default for Output {
    fn default() -> Self {
        Self {
            tail_lines: 40,
            tail_chars: 4_000,
            keep_size: ByteSize::from(Bytes::from(4_000_000)),
        }
    }
}

impl Default for History {
    fn default() -> Self {
        Self { kept_runs: 20 }
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            load_settle: Duration::from(Millis::from(60_000)),
            skip_min_runs: 3,
        }
    }
}

impl CheckqSection {
    /// This section from a resolved config (the mapping holding `checkq:`); the defaults when it is absent.
    ///
    /// # Errors
    /// The value does not fit: an unknown key, a wrong type or a bad unit.
    pub fn from_config(effective: &serde_json::Value) -> Result<Self, ob_section::SectionError> {
        <Self as Section>::load(effective)
    }
}

impl Cache {
    /// Passes and failures kept per store.
    #[must_use]
    pub fn kept(&self) -> usize {
        usize::try_from(self.kept_passes).unwrap_or(usize::MAX)
    }

    /// How long a failure is replayed, in milliseconds; `test` picks the shorter limit.
    #[must_use]
    pub fn failure_max_age_ms(&self, test: bool) -> i64 {
        let age = u64::from(Millis::from(if test {
            self.test_failure_max_age
        } else {
            self.failure_max_age
        }));

        i64::try_from(age).unwrap_or(i64::MAX)
    }

    /// The output fragments that mark a failure environmental, joined into one alternation.
    #[must_use]
    pub fn network_failure_regex(&self) -> String {
        self.network_failure_patterns.join("|")
    }
}

impl Output {
    /// Lines of tail kept.
    #[must_use]
    pub fn lines(&self) -> usize {
        usize::try_from(self.tail_lines).unwrap_or(usize::MAX)
    }

    /// Characters of tail kept.
    #[must_use]
    pub fn chars(&self) -> usize {
        usize::try_from(self.tail_chars).unwrap_or(usize::MAX)
    }

    /// Bytes of a captured run kept.
    #[must_use]
    pub fn keep_bytes(&self) -> usize {
        usize::try_from(u64::from(Bytes::from(self.keep_size))).unwrap_or(usize::MAX)
    }
}

impl History {
    /// Run times kept per repo and command.
    #[must_use]
    pub fn kept(&self) -> usize {
        usize::try_from(self.kept_runs).unwrap_or(usize::MAX)
    }
}

impl Queue {
    /// The load-average settle time, in milliseconds.
    #[must_use]
    pub fn load_settle_ms(&self) -> u64 {
        Millis::from(self.load_settle).into()
    }

    /// Passing runs a queue skip needs.
    #[must_use]
    pub fn skip_min_runs(&self) -> usize {
        usize::try_from(self.skip_min_runs).unwrap_or(usize::MAX)
    }
}

impl Section for CheckqSection {
    const NAME: &'static str = "checkq";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Repo;
    const ENV: bool = false;
}

/// Builds run on each new default-branch commit of a repo, so checks find them in the cache.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct WarmSection {
    /// A registered repo's name to its shell commands, run in order (dependency install, then the library builds).
    pub repos: BTreeMap<String, Vec<String>>,
}

impl Section for WarmSection {
    const NAME: &'static str = "warm";
    const RELOAD: Reload = Reload::Hot;
    const SCOPE: Scope = Scope::Root;
    const ENV: bool = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    #[test]
    fn warm_reads_commands_by_repo_and_refuses_unknown_keys() {
        let read = |block: serde_json::Value| {
            WarmSection::load(&json!({ "warm": block })).map(|section| section.repos)
        };

        assert_eq!(
            read(json!({ "repos": { "app": ["make"] } })).ok(),
            Some(BTreeMap::from([(
                "app".to_owned(),
                vec!["make".to_owned()]
            )]))
        );
        read(json!({ "repo": {} })).unwrap_err();
    }

    #[test]
    fn defaults_serialize_to_the_old_values() {
        let mut got = serde_json::to_value(CheckqSection::default()).unwrap_or_default();
        // the pattern list has its own test
        got["cache"]["network-failure-patterns"] = json!([]);

        assert_eq!(
            got,
            json!({
                "cache": { "kept-passes": 500, "failure-max-age": "10m", "test-failure-max-age": "2m", "network-failure-patterns": [] },
                "output": { "tail-lines": 40, "tail-chars": 4000, "keep-size": "4000000B" },
                "history": { "kept-runs": 20 },
                "queue": { "load-settle": "1m", "skip-min-runs": 3 },
            })
        );
    }

    #[test]
    fn accessors_give_the_units_the_queue_uses() {
        let got = CheckqSection::default();

        assert_eq!(
            (
                got.cache.kept(),
                got.cache.failure_max_age_ms(false),
                got.cache.failure_max_age_ms(true)
            ),
            (500, 600_000, 120_000)
        );
        assert_eq!(
            (
                got.output.lines(),
                got.output.chars(),
                got.output.keep_bytes()
            ),
            (40, 4_000, 4_000_000)
        );
        assert_eq!(
            (
                got.history.kept(),
                got.queue.load_settle_ms(),
                got.queue.skip_min_runs()
            ),
            (20, 60_000, 3)
        );
    }

    #[test]
    fn the_failure_patterns_join_into_the_old_regex() {
        let old = "ECONNREFUSED|ECONNRESET|ETIMEDOUT|ENOTFOUND|EAI_AGAIN|ENETUNREACH|EHOSTUNREACH|ERR_SOCKET_TIMEOUT|socket hang up|FetchError|getaddrinfo|could not resolve host|network is unreachable|connection (?:refused|reset|timed out)|TLS handshake timeout";

        assert_eq!(Cache::default().network_failure_regex(), old);
    }

    #[test]
    fn an_empty_section_loads_the_defaults() {
        assert_eq!(
            CheckqSection::from_config(&json!({ "checkq": {} })).ok(),
            Some(CheckqSection::default())
        );
        assert_eq!(
            CheckqSection::from_config(&json!({})).ok(),
            Some(CheckqSection::default())
        );
    }

    #[test]
    fn a_typo_is_refused() {
        let err =
            CheckqSection::from_config(&json!({ "checkq": { "cache": { "kept-pases": 3 } } }));

        assert_eq!(err.map(|_| ()).is_err(), true);
    }
}
