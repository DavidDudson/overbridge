//! The stall watchdog, exit codes and the messages of a stopped run (`src/check-queue.ts`).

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
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CpuSample {
    pub cpu_seconds: f64,
    pub since_ms: i64,
}

/// What the watchdog of a running command has seen.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunWatch {
    pub sample: Option<CpuSample>,
    pub sampled_ms: i64,
    /// When the command started, in epoch milliseconds.
    pub started_ms: i64,
}

/// Keep the previous sample while the CPU time stands still, so `since_ms` marks when it stopped moving.
#[must_use]
pub fn next_sample(prev: Option<CpuSample>, cpu_seconds: f64, now_ms: i64) -> CpuSample {
    match prev {
        Some(path) if (path.cpu_seconds - cpu_seconds).abs() < f64::EPSILON => path,
        _ => CpuSample {
            cpu_seconds,
            since_ms: now_ms,
        },
    }
}

#[expect(
    clippy::cast_possible_wrap,
    reason = "a configured number of seconds is far below i64::MAX"
)]
#[must_use]
pub const fn seconds_to_ms(seconds: u64) -> i64 {
    (seconds as i64).saturating_mul(1_000)
}

#[must_use]
pub const fn is_stalled(sample: CpuSample, now_ms: i64, stall_seconds: u64) -> bool {
    now_ms - sample.since_ms >= seconds_to_ms(stall_seconds)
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
            "--timeout-seconds {res} is over the {limit_seconds}s limit (check-queue.timeout-seconds in the root config.yml); it can only lower it. Split the command into smaller checks instead"
        )
    })
}

/// Why a run was stopped at its time limit, and what the agent does next: the limit is fixed, so the work has to shrink.
#[must_use]
pub fn timed_out_message(limit_seconds: u64) -> String {
    format!(
        "stopped after {limit_seconds}s (the time limit; exit 124, NOT a pass and NOT a failure of the code: nothing was verified). This task is too big for one check: split it into smaller ones (one spec file, one project, or an affected-only mode such as `--changed origin/<base>`) and run each as its own check. Don't rerun it unchanged. If the command is necessary and slow, the user can give it a longer limit with a check-queue.timeout-rules entry (or heavy-timeout-seconds) in the root config.yml"
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchVerdict {
    pub reason: StopReason,
    pub message: String,
}

/// One watchdog tick over a running command at `now_ms`: the reason to stop it, if any.
///
/// Timeout wins over a stall; the
/// CPU is read (`cpu_seconds`) only when a sample is due, and `watch` keeps the last sample between ticks.
pub fn watch_step(
    watch: &mut RunWatch,
    now_ms: i64,
    timeout_seconds: u64,
    stall_seconds: u64,
    cpu_seconds: impl FnOnce() -> f64,
) -> Option<WatchVerdict> {
    if now_ms - watch.started_ms >= seconds_to_ms(timeout_seconds) {
        return Some(WatchVerdict {
            reason: StopReason::TimedOut,
            message: timed_out_message(timeout_seconds),
        });
    }

    if now_ms - watch.sampled_ms < sample_interval_ms(stall_seconds) {
        return None;
    }

    watch.sampled_ms = now_ms;
    let sample = next_sample(watch.sample, cpu_seconds(), now_ms);
    watch.sample = Some(sample);

    is_stalled(sample, now_ms, stall_seconds).then(|| WatchVerdict {
        reason: StopReason::Stalled,
        message: format!("killed: it used no CPU for {stall_seconds}s (stall-seconds)"),
    })
}

/// The wait an agent's check may take.
///
/// It is `wait-seconds`, cut so that the wait, the run and the margin fit in one Bash call (600 s). A check that gives up in time exits 75 with its reason; one past the call dies with no answer.
#[must_use]
pub fn agent_wait_seconds(wait_seconds: u64, timeout_seconds: u64) -> u64 {
    const BASH_TOOL_TIMEOUT_SECONDS: u64 = 600;
    const GIVE_UP_MARGIN_SECONDS: u64 = 30;

    wait_seconds
        .min(
            BASH_TOOL_TIMEOUT_SECONDS
                .saturating_sub(timeout_seconds)
                .saturating_sub(GIVE_UP_MARGIN_SECONDS),
        )
        .max(1)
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
        let mut writer = RunWatch {
            sample: None,
            sampled_ms: 0,
            started_ms: 0,
        };
        let stall = 40; // samples every 10 s
        let mut tick = |now: i64, cpu: f64| {
            watch_step(&mut writer, now, 3_600, stall, || cpu).map(|value| value.reason)
        };

        assert_eq!(tick(10_000, 1.0), None);
        assert_eq!(tick(20_000, 1.0), None);
        assert_eq!(tick(30_000, 2.0), None, "CPU moved, the window restarts");
        assert_eq!(tick(60_000, 2.0), None);
        assert_eq!(tick(70_000, 2.0), Some(StopReason::Stalled));
    }

    #[test]
    fn a_timeout_wins_over_a_stall_and_skips_the_cpu_read() {
        let mut writer = RunWatch {
            sample: Some(CpuSample {
                cpu_seconds: 1.0,
                since_ms: 0,
            }),
            sampled_ms: 0,
            started_ms: 0,
        };
        let mut cpu_reads = 0;
        let value = watch_step(&mut writer, 100_000, 100, 10, || {
            cpu_reads += 1;
            1.0
        });
        assert_eq!(cpu_reads, 0, "no CPU read at the limit");
        assert_eq!(
            value,
            Some(WatchVerdict {
                reason: StopReason::TimedOut,
                message: timed_out_message(100)
            })
        );
    }

    #[test]
    fn stall_message_names_the_setting() {
        let mut writer = RunWatch {
            sample: Some(CpuSample {
                cpu_seconds: 1.0,
                since_ms: 0,
            }),
            sampled_ms: 0,
            started_ms: 0,
        };
        let value = watch_step(&mut writer, 50_000, 3_600, 40, || 1.0);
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
    #[case(300, 200, 300)]
    #[case(300, 500, 70)]
    #[case(20, 200, 20)]
    #[case(300, 590, 1)]
    #[case(300, 900, 1)]
    fn agent_wait(#[case] wait: u64, #[case] timeout: u64, #[case] expected: u64) {
        assert_eq!(agent_wait_seconds(wait, timeout), expected);
    }

    #[test]
    fn refuses_only_a_raised_limit() {
        assert_eq!(timeout_refusal(Some(300), 300), None);
        assert_eq!(timeout_refusal(None, 300), None);
        assert_eq!(
            timeout_refusal(Some(301), 300),
            Some("--timeout-seconds 301 is over the 300s limit (check-queue.timeout-seconds in the root config.yml); it can only lower it. Split the command into smaller checks instead".to_owned())
        );
    }
}
