//! Where one check of a head commit stands, and how far a list of them is.

use serde_json::{Value, json};

/// The state of a check run or a commit status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    Waiting,
    Passed,
    Failed,
    Skipped,
}

impl JobState {
    /// From a check run's `status` and `conclusion`, or a commit status's `state`; none for one that names neither.
    #[must_use]
    pub fn of(status: Option<&str>, conclusion: Option<&str>, state: Option<&str>) -> Option<Self> {
        match (status, conclusion, state) {
            (Some("COMPLETED"), Some("SUCCESS" | "NEUTRAL"), _) | (None, _, Some("SUCCESS")) => {
                Some(Self::Passed)
            }
            (Some("COMPLETED"), Some("SKIPPED" | "STALE"), _) => Some(Self::Skipped),
            (Some("COMPLETED"), _, _) | (None, _, Some("FAILURE" | "ERROR")) => Some(Self::Failed),
            (Some("IN_PROGRESS"), _, _) | (None, _, Some("PENDING")) => Some(Self::Running),
            (Some("WAITING"), _, _) => Some(Self::Waiting),
            (Some(_), _, _) | (None, _, Some("EXPECTED")) => Some(Self::Queued),
            _ => None,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Skipped => "skipped",
        }
    }

    #[must_use]
    pub const fn finished(self) -> bool {
        matches!(self, Self::Passed | Self::Failed | Self::Skipped)
    }
}

/// A PR row's `jobs` field: `done`, `total` and `running`; none for no jobs.
#[must_use]
pub fn job_counts(states: impl IntoIterator<Item = JobState>) -> Option<Value> {
    let (done, running, total) =
        states
            .into_iter()
            .fold((0_u64, 0_u64, 0_u64), |(done, running, total), state| {
                (
                    done.saturating_add(u64::from(state.finished())),
                    running.saturating_add(u64::from(state == JobState::Running)),
                    total.saturating_add(1),
                )
            });

    (total > 0).then(|| json!({"done": done, "total": total, "running": running}))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{JobState, job_counts};

    #[test]
    fn a_check_run_and_a_commit_status_read_as_one_state() {
        let cases = [
            (
                (Some("COMPLETED"), Some("NEUTRAL"), None),
                Some(JobState::Passed),
            ),
            (
                (Some("COMPLETED"), Some("SKIPPED"), None),
                Some(JobState::Skipped),
            ),
            (
                (Some("COMPLETED"), Some("CANCELLED"), None),
                Some(JobState::Failed),
            ),
            ((Some("IN_PROGRESS"), None, None), Some(JobState::Running)),
            ((Some("WAITING"), None, None), Some(JobState::Waiting)),
            ((Some("QUEUED"), None, None), Some(JobState::Queued)),
            ((None, None, Some("PENDING")), Some(JobState::Running)),
            ((None, None, Some("ERROR")), Some(JobState::Failed)),
            ((None, None, None), None),
        ];

        for ((status, conclusion, state), want) in cases {
            assert_eq!(
                JobState::of(status, conclusion, state),
                want,
                "{status:?} {conclusion:?} {state:?}"
            );
        }
    }

    #[test]
    fn counts_take_a_skipped_job_as_done() {
        let states = [
            JobState::Skipped,
            JobState::Failed,
            JobState::Running,
            JobState::Queued,
        ];

        assert_eq!(
            job_counts(states),
            Some(json!({"done": 2, "total": 4, "running": 1}))
        );
        assert_eq!(job_counts([]), None);
    }
}
