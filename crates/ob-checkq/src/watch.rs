//! The stall watchdog, exit codes and the messages of a stopped run.

/// Exit codes of `overbridge check` itself.
pub mod exit {
    /// No turn, or the load stayed high, within `wait-seconds`.
    pub const GAVE_UP: i32 = 75;
    pub const TIMED_OUT: i32 = 124;
    pub const STALLED: i32 = 137;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    TimedOut,
    Stalled,
}

#[must_use]
pub const fn exit_for(reason: StopReason) -> i32 {
    match reason {
        StopReason::TimedOut => exit::TIMED_OUT,
        StopReason::Stalled => exit::STALLED,
    }
}

/// When the process group's CPU time last moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuSample {
    pub cpu_ms: u64,
    pub since_ms: i64,
}

/// What the watchdog of a running command has seen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watchdog {
    pub sample: Option<CpuSample>,
    pub sampled_ms: i64,
    /// When the command started, in epoch milliseconds.
    pub started_ms: i64,
}

/// Keep the previous sample while the CPU time stands still, so `since_ms` marks when it stopped moving.
#[must_use]
pub const fn next_sample(prev: Option<CpuSample>, cpu_ms: u64, now_ms: i64) -> CpuSample {
    match prev {
        Some(path) if path.cpu_ms == cpu_ms => path,
        _ => CpuSample {
            cpu_ms,
            since_ms: now_ms,
        },
    }
}

#[must_use]
pub fn seconds_to_ms(seconds: u64) -> i64 {
    i64::try_from(seconds)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000)
}

#[must_use]
pub fn is_stalled(sample: CpuSample, now_ms: i64, stall_seconds: u64) -> bool {
    now_ms.saturating_sub(sample.since_ms) >= seconds_to_ms(stall_seconds)
}

/// How often the holder samples CPU: often enough to see a stall within a quarter of `stall-seconds`.
#[must_use]
pub fn sample_interval_ms(stall_seconds: u64) -> i64 {
    const MAX_SAMPLE_MS: i64 = 15_000;
    MAX_SAMPLE_MS.min(seconds_to_ms(stall_seconds) / 4)
}

/// Why `--timeout-seconds` was refused: it may only lower the root config's limit, never raise it.
#[must_use]
pub fn timeout_refusal(requested_seconds: Option<u64>, limit_seconds: u64) -> Option<String> {
    requested_seconds.filter(|res| *res > limit_seconds).map(|res| {
        format!(
            "--timeout-seconds {res} is over the {limit_seconds}s limit (check-queue.timeout-seconds in the root config.yml). The flag can only lower it. Split the command into smaller checks"
        )
    })
}

/// Why a run was stopped at its time limit, and what the agent does next: the limit is fixed, so the work has to shrink.
#[must_use]
pub fn timed_out_message(limit_seconds: u64) -> String {
    format!(
        "stopped after {limit_seconds}s (the time limit, exit 124). This is NOT a pass and NOT a failure of the code. Nothing was verified. The task is too big for one check. Split it (one spec file, one project, or an affected-only mode such as `--changed origin/<base>`) and run each part as its own check. Do not rerun it unchanged. If the command is necessary and slow, the user can raise its limit with a check-queue.timeout-rules entry (or heavy-timeout-seconds) in the root config.yml"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub reason: StopReason,
    pub message: String,
}

/// One watchdog tick over a running command at `now_ms`: the reason to stop it, if any.
///
/// Timeout wins over a stall; the CPU is read (`cpu_ms`) only when a sample is due, and `watch` keeps the last sample between ticks.
pub fn advance(
    watch: &mut Watchdog,
    now_ms: i64,
    timeout_seconds: u64,
    stall_seconds: u64,
    cpu_ms: impl FnOnce() -> u64,
) -> Option<Verdict> {
    if now_ms.saturating_sub(watch.started_ms) >= seconds_to_ms(timeout_seconds) {
        return Some(Verdict {
            reason: StopReason::TimedOut,
            message: timed_out_message(timeout_seconds),
        });
    }

    if now_ms.saturating_sub(watch.sampled_ms) < sample_interval_ms(stall_seconds) {
        return None;
    }

    watch.sampled_ms = now_ms;
    let sample = next_sample(watch.sample, cpu_ms(), now_ms);
    watch.sample = Some(sample);

    is_stalled(sample, now_ms, stall_seconds).then(|| Verdict {
        reason: StopReason::Stalled,
        message: format!("killed: it used no CPU for {stall_seconds}s (stall-seconds)"),
    })
}

/// The wait an agent's check may take.
///
/// It is `wait-seconds`, cut so that the wait, the run and the margin fit in the agent's Bash call
/// (`call_seconds`), but never cut below 30 s: a limit too long to fit is no reason to give up at once.
/// A check that gives up in time exits 75 with its reason.
#[must_use]
pub fn agent_wait_seconds(wait_seconds: u64, timeout_seconds: u64, call_seconds: u64) -> u64 {
    const GIVE_UP_MARGIN_SECONDS: u64 = 30;
    const MIN_WAIT_SECONDS: u64 = 30;

    wait_seconds.min(
        call_seconds
            .saturating_sub(timeout_seconds)
            .saturating_sub(GIVE_UP_MARGIN_SECONDS)
            .max(MIN_WAIT_SECONDS),
    )
}

/// Env override for the KILL grace, so a test need not wait the default.
pub const KILL_GRACE_ENV: &str = "OVERBRIDGE_CHECK_KILL_GRACE_MS";

/// How long to wait after TERM before KILL: the env's positive integer, else the 10 s default.
#[must_use]
pub fn kill_grace_ms(env_value: Option<&str>) -> u64 {
    env_value
        .filter(|value| {
            !value.starts_with('0')
                && !value.is_empty()
                && value.bytes().all(|right| right.is_ascii_digit())
        })
        .and_then(|value| value.parse().ok())
        .unwrap_or(10_000)
}

/// How a check run ended, from its exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    Failed,
    TimedOut,
    Stalled,
    GaveUp,
    Killed,
}

#[must_use]
pub const fn outcome_of(exit_code: i32, killed: bool) -> Outcome {
    if killed {
        Outcome::Killed
    } else {
        match exit_code {
            0 => Outcome::Passed,
            exit::GAVE_UP => Outcome::GaveUp,
            exit::TIMED_OUT => Outcome::TimedOut,
            exit::STALLED => Outcome::Stalled,
            _ => Outcome::Failed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn a_stall_needs_the_cpu_to_stand_still_for_the_whole_window() {
        let mut writer = Watchdog {
            sample: None,
            sampled_ms: 0,
            started_ms: 0,
        };
        let stall = 40; // samples every 10 s
        let mut tick = |now: i64, cpu: u64| {
            advance(&mut writer, now, 3_600, stall, || cpu).map(|value| value.reason)
        };

        assert_eq!(tick(10_000, 1), None);
        assert_eq!(tick(20_000, 1), None);
        assert_eq!(tick(30_000, 2), None, "CPU moved, the window restarts");
        assert_eq!(tick(60_000, 2), None);
        assert_eq!(tick(70_000, 2), Some(StopReason::Stalled));
    }

    #[test]
    fn a_timeout_wins_over_a_stall_and_skips_the_cpu_read() {
        let mut writer = Watchdog {
            sample: Some(CpuSample {
                cpu_ms: 1,
                since_ms: 0,
            }),
            sampled_ms: 0,
            started_ms: 0,
        };
        let mut cpu_reads = 0;
        let value = advance(&mut writer, 100_000, 100, 10, || {
            cpu_reads += 1;
            1
        });
        assert_eq!(cpu_reads, 0, "no CPU read at the limit");
        assert_eq!(
            value,
            Some(Verdict {
                reason: StopReason::TimedOut,
                message: timed_out_message(100)
            })
        );
    }

    #[test]
    fn stall_message_names_the_setting() {
        let mut writer = Watchdog {
            sample: Some(CpuSample {
                cpu_ms: 1,
                since_ms: 0,
            }),
            sampled_ms: 0,
            started_ms: 0,
        };
        let value = advance(&mut writer, 50_000, 3_600, 40, || 1);
        assert_eq!(
            value.map(|value| value.message),
            Some("killed: it used no CPU for 40s (stall-seconds)".to_owned())
        );
    }

    #[rstest]
    #[case(10, 2_500)]
    #[case(40, 10_000)]
    #[case(600, 15_000)]
    fn sampling_interval(#[case] stall: u64, #[case] expected: i64) {
        assert_eq!(sample_interval_ms(stall), expected);
    }

    #[rstest]
    #[case(0, false, Outcome::Passed)]
    #[case(1, false, Outcome::Failed)]
    #[case(75, false, Outcome::GaveUp)]
    #[case(124, false, Outcome::TimedOut)]
    #[case(137, false, Outcome::Stalled)]
    #[case(137, true, Outcome::Killed)]
    fn outcomes(#[case] code: i32, #[case] killed: bool, #[case] expected: Outcome) {
        assert_eq!(outcome_of(code, killed), expected);
    }

    #[rstest]
    #[case(None, 10_000)]
    #[case(Some("250"), 250)]
    #[case(Some("0"), 10_000)]
    #[case(Some("-5"), 10_000)]
    #[case(Some("1.5"), 10_000)]
    #[case(Some(""), 10_000)]
    fn kill_grace(#[case] env: Option<&str>, #[case] expected: u64) {
        assert_eq!(kill_grace_ms(env), expected);
    }

    #[rstest]
    #[case(300, 200, 600, 300)]
    #[case(300, 500, 600, 70)]
    #[case(20, 200, 600, 20)]
    #[case(300, 560, 600, 30)]
    #[case(3600, 1800, 600, 30)]
    #[case(20, 900, 600, 20)]
    #[case(3600, 1800, 1860, 30)]
    #[case(3600, 120, 1860, 1710)]
    fn agent_wait(
        #[case] wait: u64,
        #[case] timeout: u64,
        #[case] call: u64,
        #[case] expected: u64,
    ) {
        assert_eq!(agent_wait_seconds(wait, timeout, call), expected);
    }

    #[test]
    fn refuses_only_a_raised_limit() {
        assert_eq!(timeout_refusal(Some(300), 300), None);
        assert_eq!(timeout_refusal(None, 300), None);
        assert_eq!(
            timeout_refusal(Some(301), 300),
            Some("--timeout-seconds 301 is over the 300s limit (check-queue.timeout-seconds in the root config.yml). The flag can only lower it. Split the command into smaller checks".to_owned())
        );
    }
}
