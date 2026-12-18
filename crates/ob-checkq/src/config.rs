//! The `checkq:` config section: the check queue's cache, output, history and scope tunables.
//!
//! Every default is the constant it replaces, written as a literal. The constants stay where they are
//! until a consumer reads this section; `defaults_are_the_old_constants` pins both to the same values.
//! Existing `check-queue:` keys (parallelism, waits, stalls) keep their block and are not repeated here.

use ob_section::{Reload, Scope, Section};
use ob_units::{ByteSize, Bytes, Duration, Millis};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Check queue tunables beyond the `check-queue:` block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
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
    /// The wait an agent's check may take inside one tool call.
    pub agent_call: AgentCall,
    /// How long to wait for a killed run to exit.
    pub kill_wait: Duration,
    /// How a command is recognised as a test run that needs scoping.
    pub scope: TestRuns,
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

/// Fitting a check's wait into one agent tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct AgentCall {
    /// The longest one tool call may run.
    pub limit: Duration,
    /// Slack left so a check gives up before the call is cut.
    pub margin: Duration,
}

/// Test-run detection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case", deny_unknown_fields, default)]
pub struct TestRuns {
    /// Package script or target names that run a whole test suite.
    pub test_targets: Vec<String>,
    /// Test runner programs that must be given spec files or a changed-only flag.
    pub test_runners: Vec<String>,
    /// Spec files named before the list is called too wide to be a scope.
    pub max_specs: u32,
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

impl Default for AgentCall {
    fn default() -> Self {
        Self {
            limit: Duration::from(Millis::from(600_000)),
            margin: Duration::from(Millis::from(30_000)),
        }
    }
}

impl Default for TestRuns {
    fn default() -> Self {
        Self {
            test_targets: ["test", "test:unit"].map(str::to_owned).to_vec(),
            test_runners: ["vitest", "jest"].map(str::to_owned).to_vec(),
            max_specs: 5,
        }
    }
}

impl Default for CheckqSection {
    fn default() -> Self {
        Self {
            cache: Cache::default(),
            output: Output::default(),
            history: History::default(),
            queue: Queue::default(),
            agent_call: AgentCall::default(),
            kill_wait: Duration::from(Millis::from(2_000)),
            scope: TestRuns::default(),
        }
    }
}

impl Section for CheckqSection {
    const NAME: &'static str = "checkq";
    const RELOAD: Reload = Reload::Restart;
    const SCOPE: Scope = Scope::Repo;
    const ENV: bool = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{estimate, gate, pass, run};
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    fn wide(count: u32) -> usize {
        usize::try_from(count).unwrap_or(usize::MAX)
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
                "agent-call": { "limit": "10m", "margin": "30s" },
                "kill-wait": "2s",
                "scope": { "test-targets": ["test", "test:unit"], "test-runners": ["vitest", "jest"], "max-specs": 5 },
            })
        );
    }

    #[rstest]
    #[case::kept_passes(wide(CheckqSection::default().cache.kept_passes), pass::KEPT_PASSES)]
    #[case::pass_tail_lines(wide(CheckqSection::default().output.tail_lines), pass::TAIL_LINES)]
    #[case::run_tail_lines(wide(CheckqSection::default().output.tail_lines), run::TAIL_LINES)]
    #[case::pass_tail_chars(wide(CheckqSection::default().output.tail_chars), pass::TAIL_CHARS)]
    #[case::run_tail_chars(wide(CheckqSection::default().output.tail_chars), run::TAIL_CHARS)]
    #[case::kept_runs(wide(CheckqSection::default().history.kept_runs), estimate::KEPT_RUNS)]
    #[case::skip_min_runs(wide(CheckqSection::default().queue.skip_min_runs), gate::SKIP_MIN_RUNS)]
    #[case::keep_bytes(4_000_000, run::KEEP_BYTES)]
    fn defaults_match_the_constants_still_in_use(#[case] default: usize, #[case] constant: usize) {
        assert_eq!(default, constant);
    }

    #[test]
    fn the_failure_patterns_join_into_the_old_regex() {
        let old = "ECONNREFUSED|ECONNRESET|ETIMEDOUT|ENOTFOUND|EAI_AGAIN|ENETUNREACH|EHOSTUNREACH|ERR_SOCKET_TIMEOUT|socket hang up|FetchError|getaddrinfo|could not resolve host|network is unreachable|connection (?:refused|reset|timed out)|TLS handshake timeout";

        assert_eq!(Cache::default().network_failure_patterns.join("|"), old);
    }

    #[test]
    fn an_empty_section_loads_the_defaults() {
        let loaded = CheckqSection::load(&serde_json::json!({ "checkq": {} }));

        assert_eq!(loaded.ok(), Some(CheckqSection::default()));
    }
}
