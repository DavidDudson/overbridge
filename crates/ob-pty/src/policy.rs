use std::time::Duration;

pub const QUICK_EXIT: Duration = Duration::from_secs(5);
const QUICK_EXITS_BEFORE_BACKOFF: u32 = 3;
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Wait after a launch that started no process.
pub const SPAWN_RETRY: Duration = Duration::from_secs(2);

/// SIGTERM to SIGKILL wait on relaunch.
pub const RELAUNCH_KILL: Duration = Duration::from_secs(10);

/// The tab or session went away: stop instead of restarting.
pub const STOP_SIGNALS: [&str; 3] = ["SIGHUP", "SIGTERM", "SIGKILL"];

pub const CONTINUE_FLAG: &str = "--continue";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartPlan {
    pub streak: u32,
    pub delay: Duration,
}

/// No wait until three quick exits in a row, then 1 s, 2 s, 4 s, up to 30 s.
#[must_use]
pub fn restart_after(elapsed: Duration, streak: u32) -> RestartPlan {
    let next = if elapsed < QUICK_EXIT {
        streak.saturating_add(1)
    } else {
        0
    };
    if next < QUICK_EXITS_BEFORE_BACKOFF {
        return RestartPlan {
            streak: next,
            delay: Duration::ZERO,
        };
    }
    let exp = next.saturating_sub(QUICK_EXITS_BEFORE_BACKOFF).min(16);
    let delay = Duration::from_secs(1_u64 << exp).min(MAX_BACKOFF);

    RestartPlan {
        streak: next,
        delay,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExitFacts {
    pub elapsed: Duration,
    pub streak: u32,
    /// The user ended the session (`/exit`): the workspace is going away, so it stays closed.
    pub ended_for_good: bool,
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterExit {
    Stop,
    Restart {
        streak: u32,
        delay: Duration,
        args: Vec<String>,
    },
}

/// Resumes (`--continue`), backing off on quick exits; a second quick exit starts fresh.
#[must_use]
pub fn after_agent_exit(facts: &ExitFacts) -> AfterExit {
    if facts.ended_for_good
        || facts
            .signal
            .as_deref()
            .is_some_and(|signal| STOP_SIGNALS.contains(&signal))
    {
        return AfterExit::Stop;
    }
    let next = restart_after(facts.elapsed, facts.streak);

    AfterExit::Restart {
        streak: next.streak,
        delay: next.delay,
        args: if next.streak <= 1 {
            vec![CONTINUE_FLAG.to_owned()]
        } else {
            Vec::new()
        },
    }
}

/// Only the args before the `--` that starts the prompt are flags.
#[must_use]
pub fn without_continue(args: &[String]) -> Vec<String> {
    let split = args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or(args.len());
    let (flags, tail) = args.split_at(split);

    flags
        .iter()
        .filter(|arg| *arg != CONTINUE_FLAG)
        .chain(tail)
        .cloned()
        .collect()
}

/// `--continue` fails at once with no conversation, so it is then dropped; a restart after a failed first
/// launch repeats that launch's arguments.
#[must_use]
pub fn launch_args(args: &[String], can_resume: bool, first_args: &[String]) -> Vec<String> {
    if can_resume || !args.iter().any(|arg| arg == CONTINUE_FLAG) {
        return args.to_vec();
    }
    if args.iter().all(|arg| arg == CONTINUE_FLAG) {
        without_continue(first_args)
    } else {
        without_continue(args)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rstest::rstest;

    use super::{
        AfterExit, ExitFacts, after_agent_exit, launch_args, restart_after, without_continue,
    };

    fn strs(items: &[&str]) -> Vec<String> {
        items.iter().map(|text| (*text).to_owned()).collect()
    }

    #[rstest]
    #[case::slow_resets(Duration::from_secs(60), 2, 0, 0)]
    #[case::first_quick(Duration::from_secs(1), 0, 1, 0)]
    #[case::second_quick(Duration::from_secs(1), 1, 2, 0)]
    #[case::third_quick_waits_1s(Duration::from_secs(1), 2, 3, 1)]
    #[case::fourth_waits_2s(Duration::from_secs(1), 3, 4, 2)]
    #[case::seventh_waits_16s(Duration::from_secs(1), 6, 7, 16)]
    #[case::capped_at_30s(Duration::from_secs(1), 9, 10, 30)]
    #[case::huge_streak_does_not_overflow(Duration::from_secs(1), u32::MAX, u32::MAX, 30)]
    fn backoff(
        #[case] ran: Duration,
        #[case] streak: u32,
        #[case] want: u32,
        #[case] delay_s: u64,
    ) {
        let plan = restart_after(ran, streak);
        assert_eq!(
            (plan.streak, plan.delay),
            (want, Duration::from_secs(delay_s)),
            "plan"
        );
    }

    fn facts(streak: u32, ended: bool, signal: Option<&str>) -> ExitFacts {
        ExitFacts {
            elapsed: Duration::from_secs(1),
            streak,
            ended_for_good: ended,
            signal: signal.map(str::to_owned),
        }
    }

    #[rstest]
    #[case::ended_for_good(facts(0, true, None), AfterExit::Stop)]
    #[case::hangup(facts(0, false, Some("SIGHUP")), AfterExit::Stop)]
    #[case::terminated(facts(0, false, Some("SIGTERM")), AfterExit::Stop)]
    #[case::killed(facts(0, false, Some("SIGKILL")), AfterExit::Stop)]
    #[case::first_quick_exit_resumes(facts(0, false, None), AfterExit::Restart { streak: 1, delay: Duration::ZERO, args: strs(&["--continue"]) })]
    #[case::other_signal_resumes(facts(0, false, Some("SIGSEGV")), AfterExit::Restart { streak: 1, delay: Duration::ZERO, args: strs(&["--continue"]) })]
    #[case::second_quick_exit_starts_fresh(facts(1, false, None), AfterExit::Restart { streak: 2, delay: Duration::ZERO, args: Vec::new() })]
    fn after_exit(#[case] facts: ExitFacts, #[case] want: AfterExit) {
        assert_eq!(after_agent_exit(&facts), want);
    }

    #[rstest]
    #[case::flag_only(&["--continue"], &[])]
    #[case::keeps_others(&["--model", "opus", "--continue"], &["--model", "opus"])]
    #[case::prompt_after_separator_untouched(&["--continue", "--", "--continue"], &["--", "--continue"])]
    fn strips_resume(#[case] args: &[&str], #[case] want: &[&str]) {
        assert_eq!(without_continue(&strs(args)), strs(want));
    }

    #[rstest]
    #[case::can_resume(&["--continue"], true, &["x"], &["--continue"])]
    #[case::no_flag(&["--model", "a"], false, &["x"], &["--model", "a"])]
    #[case::only_resume_repeats_first(&["--continue"], false, &["--model", "a", "--", "hi"], &["--model", "a", "--", "hi"])]
    #[case::drops_resume_from_mixed(&["--continue", "--", "hi"], false, &["x"], &["--", "hi"])]
    fn launch(
        #[case] args: &[&str],
        #[case] can_resume: bool,
        #[case] first: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(
            launch_args(&strs(args), can_resume, &strs(first)),
            strs(want)
        );
    }
}
