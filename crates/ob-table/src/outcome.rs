//! How one check row ended, derived from the fields history stores, so it covers old records.

/// One check row's outcome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Outcome {
    #[default]
    Passed,
    Failed,
    /// The queue gave up (exit 75): the command never started.
    NeverRan,
    TimedOut,
    Stalled,
    Killed,
    MissingTool,
    /// Answered from the pass store.
    Reused,
    /// Answered from the failure store.
    Replayed,
}

impl Outcome {
    pub const ALL: [Self; 9] = [
        Self::Passed,
        Self::Failed,
        Self::NeverRan,
        Self::TimedOut,
        Self::Stalled,
        Self::Killed,
        Self::MissingTool,
        Self::Reused,
        Self::Replayed,
    ];

    /// The outcome of a command that was started or queued; a store's answer is `Reused` or `Replayed`.
    #[must_use]
    pub const fn of(exit: i64, killed: bool) -> Self {
        match (killed, exit) {
            (true, _) => Self::Killed,
            (false, 0) => Self::Passed,
            (false, 75) => Self::NeverRan,
            (false, 124) => Self::TimedOut,
            (false, 127) => Self::MissingTool,
            (false, 137) => Self::Stalled,
            (false, _) => Self::Failed,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::NeverRan => "never-ran",
            Self::TimedOut => "timed-out",
            Self::Stalled => "stalled",
            Self::Killed => "killed",
            Self::MissingTool => "missing-tool",
            Self::Reused => "reused",
            Self::Replayed => "replayed",
        }
    }

    /// Whether a run reached a result, so it counts in a pass rate.
    #[must_use]
    pub const fn ran(self) -> bool {
        matches!(
            self,
            Self::Passed | Self::Failed | Self::TimedOut | Self::Stalled | Self::MissingTool
        )
    }

    /// Whether the caller got no pass, whether or not the command ran.
    #[must_use]
    pub const fn not_ok(self) -> bool {
        !matches!(self, Self::Passed | Self::Reused)
    }

    /// The next outcome a filter steps to.
    #[must_use]
    pub fn next(self) -> Self {
        Self::ALL
            .into_iter()
            .skip_while(|outcome| *outcome != self)
            .nth(1)
            .unwrap_or_default()
    }
}

/// The share of the runs that reached a result and passed, in whole percent; none when nothing ran.
#[must_use]
pub fn pass_pct(outcomes: impl IntoIterator<Item = Outcome>) -> Option<usize> {
    let (passed, ran) = outcomes.into_iter().filter(|outcome| outcome.ran()).fold(
        (0_usize, 0_usize),
        |(passed, ran), outcome| {
            (
                passed.saturating_add(usize::from(outcome == Outcome::Passed)),
                ran.saturating_add(1),
            )
        },
    );

    passed
        .saturating_mul(100)
        .saturating_add(ran / 2)
        .checked_div(ran)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::{Outcome, pass_pct};

    #[rstest]
    #[case(0, false, Outcome::Passed)]
    #[case(1, false, Outcome::Failed)]
    #[case(75, false, Outcome::NeverRan)]
    #[case(124, false, Outcome::TimedOut)]
    #[case(127, false, Outcome::MissingTool)]
    #[case(137, false, Outcome::Stalled)]
    #[case(143, true, Outcome::Killed)]
    #[case(75, true, Outcome::Killed)]
    fn an_outcome_comes_from_the_stored_exit(
        #[case] exit: i64,
        #[case] killed: bool,
        #[case] expected: Outcome,
    ) {
        assert_eq!(Outcome::of(exit, killed), expected);
    }

    #[test]
    fn a_pass_rate_leaves_out_what_reached_no_result() {
        use Outcome::{Failed, Killed, NeverRan, Passed, Replayed, Reused};

        assert_eq!(
            pass_pct([Passed, Passed, Failed, NeverRan, Killed, Reused, Replayed]),
            Some(67)
        );
        assert_eq!(pass_pct([NeverRan, Reused]), None);
    }
}
