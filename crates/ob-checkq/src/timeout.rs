//! The time limit of one run.

use serde::Deserialize;

/// Where a run's time limit came from, shown in the "time limit" line `overbridge check` prints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Default,
    Heavy,
    Rule,
    Adaptive,
}

impl Source {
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
pub struct Rule {
    #[serde(rename = "match")]
    pub pattern: String,
    pub seconds: u64,
}

/// The settings the limit is derived from; all root-config only, so a branch can't give itself longer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub timeout_seconds: u64,
    pub heavy_timeout_seconds: u64,
    pub timeout_rules: Vec<Rule>,
    /// A command's limit is at least this many times its usual passing run time; 0 turns it off.
    pub timeout_headroom: u64,
    /// The most the heavy and adaptive limits may reach; a rule is not capped.
    pub max_timeout_seconds: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub seconds: u64,
    pub source: Source,
}

const fn ceil_seconds(headroom: u64, run_ms: u64) -> u64 {
    headroom.saturating_mul(run_ms).div_ceil(1_000)
}

/// The time limit of one run.
///
/// A rule wins (first match). Otherwise the base is `timeout-seconds`, or `heavy-timeout-seconds`
/// for a heavy command when that is longer. A command that has passed before then gets at least
/// `timeout-headroom` times its usual run time, up to `max-timeout-seconds`.
#[must_use]
pub fn limit_for(
    text: &Settings,
    command: &str,
    heavy: bool,
    estimate_run_ms: Option<u64>,
) -> Limit {
    if let Some(rule) = text
        .timeout_rules
        .iter()
        .find(|res| command.contains(&res.pattern))
    {
        return Limit {
            seconds: rule.seconds,
            source: Source::Rule,
        };
    }

    let base = if heavy && text.heavy_timeout_seconds > text.timeout_seconds {
        Limit {
            seconds: text.heavy_timeout_seconds,
            source: Source::Heavy,
        }
    } else {
        Limit {
            seconds: text.timeout_seconds,
            source: Source::Default,
        }
    };

    match estimate_run_ms {
        Some(run_ms) if text.timeout_headroom > 0 => {
            let want = ceil_seconds(text.timeout_headroom, run_ms);
            let cap = base.seconds.max(text.max_timeout_seconds);

            if want > base.seconds {
                Limit {
                    seconds: want.min(cap),
                    source: Source::Adaptive,
                }
            } else {
                base
            }
        }
        _ => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn settings(headroom: u64) -> Settings {
        Settings {
            timeout_seconds: 300,
            heavy_timeout_seconds: 900,
            timeout_rules: vec![Rule {
                pattern: "e2e".to_owned(),
                seconds: 1200,
            }],
            timeout_headroom: headroom,
            max_timeout_seconds: 1800,
        }
    }

    #[rstest]
    #[case::default("vitest run a.ts", false, None, 0, (300, Source::Default))]
    #[case::heavy("nx build", true, None, 0, (900, Source::Heavy))]
    #[case::rule_wins_over_heavy(
        "nx e2e app",
        true,
        Some(900_000),
        2,
        (1200,
        Source::Rule)
    )]
    #[case::adaptive("nx build", false, Some(400_000), 2, (800, Source::Adaptive))]
    #[case::adaptive_rounds_up(
        "nx build",
        false,
        Some(200_500),
        2,
        (401,
        Source::Adaptive)
    )]
    #[case::adaptive_capped(
        "nx build",
        false,
        Some(1_500_000),
        2,
        (1800,
        Source::Adaptive)
    )]
    #[case::fast_run_keeps_base(
        "nx build",
        false,
        Some(10_000),
        2,
        (300,
        Source::Default)
    )]
    #[case::headroom_off("nx build", false, Some(400_000), 0, (300, Source::Default))]
    fn limit(
        #[case] command: &str,
        #[case] heavy: bool,
        #[case] run_ms: Option<u64>,
        #[case] headroom: u64,
        #[case] expected: (u64, Source),
    ) {
        let (seconds, source) = expected;

        assert_eq!(
            limit_for(&settings(headroom), command, heavy, run_ms),
            Limit { seconds, source }
        );
    }
}
