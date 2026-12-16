//! The time limit of one run (`src/check-timeout.ts`).

use serde::Deserialize;

/// Where a run's time limit came from, shown in the "time limit" line `overbridge check` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeoutSource {
    Default,
    Heavy,
    Rule,
    Adaptive,
}

impl TimeoutSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Heavy => "heavy",
            Self::Rule => "rule",
            Self::Adaptive => "adaptive",
        }
    }
}

/// `check-queue.timeout-rules` entry: a command that contains `pattern` (`match` in the config) gets `seconds`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct TimeoutRule {
    #[serde(rename = "match")]
    pub pattern: String,
    pub seconds: u64,
}

/// The settings the limit is derived from; all root-config only, so a branch can't give itself longer.
#[derive(Debug, Clone, PartialEq)]
pub struct TimeoutSettings {
    pub timeout_seconds: u64,
    pub heavy_timeout_seconds: u64,
    pub timeout_rules: Vec<TimeoutRule>,
    /// A command's limit is at least this many times its usual passing run time; 0 turns it off.
    pub timeout_headroom: f64,
    /// The most the heavy and adaptive limits may reach; a rule is not capped.
    pub max_timeout_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimeoutLimit {
    pub seconds: u64,
    pub source: TimeoutSource,
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the value is a non-negative whole number of seconds, rounded up first"
)]
fn ceil_seconds(headroom: f64, run_ms: f64) -> u64 {
    (headroom * run_ms / 1_000.0).ceil().max(0.0) as u64
}

/// The time limit of one run.
///
/// A rule wins (first match). Otherwise the base is `timeout-seconds`, or
/// `heavy-timeout-seconds` for a heavy command when that is longer. A command that has passed before then gets at
/// least `timeout-headroom` times its usual run time, up to `max-timeout-seconds`.
#[must_use]
pub fn timeout_for(
    text: &TimeoutSettings,
    command: &str,
    heavy: bool,
    estimate_run_ms: Option<f64>,
) -> TimeoutLimit {
    if let Some(rule) = text
        .timeout_rules
        .iter()
        .find(|res| command.contains(&res.pattern))
    {
        return TimeoutLimit {
            seconds: rule.seconds,
            source: TimeoutSource::Rule,
        };
    }

    let base = if heavy && text.heavy_timeout_seconds > text.timeout_seconds {
        TimeoutLimit {
            seconds: text.heavy_timeout_seconds,
            source: TimeoutSource::Heavy,
        }
    } else {
        TimeoutLimit {
            seconds: text.timeout_seconds,
            source: TimeoutSource::Default,
        }
    };

    match estimate_run_ms {
        Some(run_ms) if text.timeout_headroom > 0.0 => {
            let want = ceil_seconds(text.timeout_headroom, run_ms);
            let cap = base.seconds.max(text.max_timeout_seconds);

            if want > base.seconds {
                TimeoutLimit {
                    seconds: want.min(cap),
                    source: TimeoutSource::Adaptive,
                }
            } else {
                base
            }
        }
        _ => base,
    }
}

/// What a rule for a command that keeps timing out would look like, with room over the slowest run seen.
#[must_use]
pub fn suggested_rule(pattern: &str, slowest_seconds: f64) -> String {
    let seconds = ((slowest_seconds * 1.5 / 30.0).ceil() * 30.0).max(30.0);
    let quoted = serde_json::Value::String(pattern.to_owned());

    format!("check-queue: {{ timeout-rules: [{{ match: {quoted}, seconds: {seconds} }}] }}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn settings(headroom: f64) -> TimeoutSettings {
        TimeoutSettings {
            timeout_seconds: 300,
            heavy_timeout_seconds: 900,
            timeout_rules: vec![TimeoutRule {
                pattern: "e2e".to_owned(),
                seconds: 1200,
            }],
            timeout_headroom: headroom,
            max_timeout_seconds: 1800,
        }
    }

    #[rstest]
    #[case::default("vitest run a.ts", false, None, 0.0, (300, TimeoutSource::Default))]
    #[case::heavy("nx build", true, None, 0.0, (900, TimeoutSource::Heavy))]
    #[case::rule_wins_over_heavy(
        "nx e2e app",
        true,
        Some(900_000.0),
        2.0,
        (1200,
        TimeoutSource::Rule)
    )]
    #[case::adaptive("nx build", false, Some(400_000.0), 2.0, (800, TimeoutSource::Adaptive))]
    #[case::adaptive_rounds_up(
        "nx build",
        false,
        Some(200_500.0),
        2.0,
        (401,
        TimeoutSource::Adaptive)
    )]
    #[case::adaptive_capped(
        "nx build",
        false,
        Some(1_500_000.0),
        2.0,
        (1800,
        TimeoutSource::Adaptive)
    )]
    #[case::fast_run_keeps_base(
        "nx build",
        false,
        Some(10_000.0),
        2.0,
        (300,
        TimeoutSource::Default)
    )]
    #[case::headroom_off("nx build", false, Some(400_000.0), 0.0, (300, TimeoutSource::Default))]
    fn limit(
        #[case] command: &str,
        #[case] heavy: bool,
        #[case] run_ms: Option<f64>,
        #[case] headroom: f64,
        #[case] expected: (u64, TimeoutSource),
    ) {
        let (seconds, source) = expected;

        assert_eq!(
            timeout_for(&settings(headroom), command, heavy, run_ms),
            TimeoutLimit { seconds, source }
        );
    }

    #[test]
    fn suggests_a_rule_with_room() {
        assert_eq!(
            suggested_rule("nx build", 100.0),
            "check-queue: { timeout-rules: [{ match: \"nx build\", seconds: 150 }] }"
        );
        assert_eq!(
            suggested_rule("x", 1.0),
            "check-queue: { timeout-rules: [{ match: \"x\", seconds: 30 }] }"
        );
    }
}
