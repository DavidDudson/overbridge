//! A PR's checks as one mark, and as a graph of jobs.

use std::collections::BTreeMap;

use crate::{CheckResult, Ci, Claim, HeaderChecks, MainCheck};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobState {
    Queued,
    Running,
    /// Held by a gate.
    Waiting,
    Passed,
    Failed,
    Skipped,
}

impl JobState {
    #[must_use]
    pub const fn finished(self) -> bool {
        matches!(self, Self::Passed | Self::Failed | Self::Skipped)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderJob {
    pub name: String,
    /// Empty for a check no workflow ran.
    pub workflow: String,
    pub state: JobState,
    pub url: String,
    /// Epoch ms.
    pub started_at: Option<u64>,
    pub completed_at: Option<u64>,
    /// Names of the same workflow's jobs.
    pub needs: Vec<String>,
    /// How long it usually takes, once it passed before.
    pub expected_ms: Option<u64>,
    /// The usual time of the longest chain of jobs waiting on it that GitHub has not listed yet.
    pub tail_ms: Option<u64>,
}

/// When the unfinished jobs are expected to be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// Ms from now; 0 once they are past their usual time.
    In(u64),
    Unknown,
}

/// The end of the longest chain of `needs`; none when no job is left. Unknown while an unfinished
/// job has no usual time or is held by a gate.
#[must_use]
pub fn finish(jobs: &[HeaderJob], now: u64) -> Option<Finish> {
    let open: Vec<&HeaderJob> = jobs.iter().filter(|job| !job.state.finished()).collect();
    if open.is_empty() {
        return None;
    }
    let known = open
        .iter()
        .all(|job| job.state != JobState::Waiting && job.expected_ms.is_some());
    if !known {
        return Some(Finish::Unknown);
    }
    let ends = (0..open.len()).fold(vec![now; open.len()], |held, _| {
        open.iter()
            .map(|job| {
                let takes = job.expected_ms.unwrap_or(0);

                if job.state == JobState::Running {
                    let started = job.started_at.unwrap_or(now);

                    return started.saturating_add(takes).max(now);
                }

                open.iter()
                    .zip(&held)
                    .filter(|(other, _)| {
                        other.workflow == job.workflow && job.needs.contains(&other.name)
                    })
                    .map(|(_, end)| *end)
                    .max()
                    .unwrap_or(now)
                    .saturating_add(takes)
            })
            .collect()
    });
    let last = open
        .iter()
        .zip(ends)
        .map(|(job, end)| end.saturating_add(job.tail_ms.unwrap_or(0)))
        .max()
        .unwrap_or(now);

    Some(Finish::In(last.saturating_sub(now)))
}

impl From<&MainCheck> for HeaderJob {
    fn from(check: &MainCheck) -> Self {
        Self {
            name: check.name.clone(),
            workflow: check.workflow.clone().unwrap_or_default(),
            state: match check.result {
                CheckResult::Passed => JobState::Passed,
                CheckResult::Failed => JobState::Failed,
                CheckResult::Running => JobState::Running,
                CheckResult::Skipped => JobState::Skipped,
            },
            url: check.url.clone().unwrap_or_default(),
            started_at: check.started_at,
            completed_at: check.completed_at,
            needs: check.needs.clone(),
            expected_ms: None,
            tail_ms: None,
        }
    }
}

/// `6/9 passed`, with a `+` on a list that was cut short; a skipped job counts on neither side.
#[must_use]
pub fn passed_words(jobs: &[HeaderJob], cut: bool) -> String {
    let passed = count(
        jobs.iter()
            .filter(|job| job.state == JobState::Passed)
            .count(),
    );
    let ran = count(
        jobs.iter()
            .filter(|job| job.state != JobState::Skipped)
            .count(),
    );
    let more = if cut { "+" } else { "" };

    format!("{passed}/{ran}{more} passed")
}

/// The workflows the user opened or closed by hand; the rest are closed once every job of a whole list passed or was skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Folds(BTreeMap<(String, String), bool>);

impl Folds {
    /// `scope` names what the jobs belong to, such as a PR or a repo.
    #[must_use]
    pub fn is_open(&self, scope: &str, group: &JobGroup<'_>, cut: bool) -> bool {
        self.0
            .get(&(scope.to_owned(), group.workflow.to_owned()))
            .copied()
            .unwrap_or(cut || !group.settled)
    }

    pub fn set(&mut self, scope: String, workflow: String, open: bool) {
        self.0.insert((scope, workflow), open);
    }
}

/// How far a claim's checks are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClaimJobs {
    pub done: u64,
    pub total: u64,
    pub running: u64,
    pub cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CiState {
    Running,
    /// Nothing runs yet, and something is still to run.
    Waiting,
    Passed,
    Failed,
}

/// What the CI icon and its count say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CiMark {
    pub state: CiState,
    /// Done and total jobs; none when the server does not know them.
    pub count: Option<(u64, u64)>,
    /// The check list was cut short, so the counts are partial.
    pub cut: bool,
}

impl CiMark {
    /// `7/12`, with a `+` on a list that was cut short.
    #[must_use]
    pub fn label(&self) -> Option<String> {
        let more = if self.cut { "+" } else { "" };

        self.count
            .map(|(done, total)| format!("{done}/{total}{more}"))
    }

    #[must_use]
    pub fn of_checks(checks: &HeaderChecks) -> Self {
        let jobs = &checks.jobs;
        let any = |wanted: fn(JobState) -> bool| jobs.iter().any(|job| wanted(job.state));
        let failed = !checks.failing.is_empty() || any(|state| state == JobState::Failed);
        let running = if jobs.is_empty() {
            checks.pending > 0
        } else {
            any(|state| state == JobState::Running)
        };
        let state = match (failed, running, any(|state| !state.finished())) {
            (true, ..) => CiState::Failed,
            (false, true, _) => CiState::Running,
            (false, false, true) => CiState::Waiting,
            (false, false, false) => CiState::Passed,
        };
        let count = if jobs.is_empty() {
            let done = checks.passed.saturating_add(count(checks.failing.len()));

            (done, done.saturating_add(checks.pending))
        } else {
            (
                count(jobs.iter().filter(|job| job.state.finished()).count()),
                count(jobs.len()),
            )
        };

        Self {
            state,
            count: Some(count),
            cut: false,
        }
    }

    /// The claims with a PR, taken together; none when their CI is not known.
    #[must_use]
    pub fn of_claims(claims: &[Claim]) -> Option<Self> {
        let open = || claims.iter().filter(|claim| claim.pr.is_some());
        open().next()?;
        let any = |ci| open().any(|claim| claim.ci == Some(ci));
        let jobs = open()
            .filter_map(|claim| claim.jobs)
            .reduce(|one, two| ClaimJobs {
                done: one.done.saturating_add(two.done),
                total: one.total.saturating_add(two.total),
                running: one.running.saturating_add(two.running),
                cut: one.cut || two.cut,
            });
        let state = if any(Ci::Failing) || open().any(|claim| !claim.failing.is_empty()) {
            CiState::Failed
        } else if any(Ci::Pending) {
            match jobs {
                Some(jobs) if jobs.running == 0 => CiState::Waiting,
                _ => CiState::Running,
            }
        } else if open().all(|claim| claim.ci == Some(Ci::Passing)) {
            CiState::Passed
        } else {
            return None;
        };

        Some(Self {
            state,
            count: jobs.map(|jobs| (jobs.done, jobs.total)),
            cut: jobs.is_some_and(|jobs| jobs.cut),
        })
    }
}

fn count(length: usize) -> u64 {
    u64::try_from(length).unwrap_or(u64::MAX)
}

/// One workflow's jobs, laid out left to right by what they need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobGroup<'a> {
    pub workflow: &'a str,
    pub columns: Vec<Vec<&'a HeaderJob>>,
    pub done: u64,
    pub total: u64,
    /// Every job passed or was skipped.
    pub settled: bool,
    /// From the first start to the last end, or to `now` while a job is unfinished.
    pub elapsed_ms: Option<u64>,
}

/// A job's column is the longest chain of `needs` behind it; a loop stops at the group's size.
fn depths(jobs: &[&HeaderJob]) -> Vec<usize> {
    (0..jobs.len()).fold(vec![0; jobs.len()], |held, _| {
        jobs.iter()
            .map(|job| {
                jobs.iter()
                    .zip(&held)
                    .filter(|(other, _)| job.needs.contains(&other.name))
                    .map(|(_, depth)| depth.saturating_add(1).min(jobs.len()))
                    .max()
                    .unwrap_or(0)
            })
            .collect()
    })
}

fn group<'a>(workflow: &'a str, jobs: &[&'a HeaderJob], now: u64) -> JobGroup<'a> {
    let placed: Vec<_> = jobs.iter().copied().zip(depths(jobs)).collect();
    let deepest = placed.iter().map(|(_, depth)| *depth).max().unwrap_or(0);
    let columns = (0..=deepest)
        .map(|column| {
            placed
                .iter()
                .filter(|(_, depth)| *depth == column)
                .map(|(job, _)| *job)
                .collect::<Vec<_>>()
        })
        .filter(|column| !column.is_empty())
        .collect();
    let started = jobs.iter().filter_map(|job| job.started_at).min();
    let ended = if jobs.iter().all(|job| job.state.finished()) {
        jobs.iter().filter_map(|job| job.completed_at).max()
    } else {
        Some(now)
    };

    JobGroup {
        workflow,
        columns,
        done: count(jobs.iter().filter(|job| job.state.finished()).count()),
        total: count(jobs.len()),
        settled: jobs
            .iter()
            .all(|job| matches!(job.state, JobState::Passed | JobState::Skipped)),
        elapsed_ms: started.zip(ended).map(|(from, to)| to.saturating_sub(from)),
    }
}

/// The jobs grouped by workflow, in the order each is first listed.
#[must_use]
pub fn job_groups(jobs: &[HeaderJob], now: u64) -> Vec<JobGroup<'_>> {
    jobs.iter()
        .enumerate()
        .filter(|(at, job)| {
            jobs.iter()
                .take(*at)
                .all(|before| before.workflow != job.workflow)
        })
        .map(|(_, first)| {
            let members: Vec<_> = jobs
                .iter()
                .filter(|job| job.workflow == first.workflow)
                .collect();

            group(&first.workflow, &members, now)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{CiMark, CiState, Finish, HeaderJob, JobState, finish, job_groups, passed_words};
    use crate::{Folds, HeaderChecks};

    fn job(name: &str, workflow: &str, state: JobState, needs: &[&str]) -> HeaderJob {
        HeaderJob {
            name: name.to_owned(),
            workflow: workflow.to_owned(),
            state,
            url: String::new(),
            started_at: Some(1_000),
            completed_at: state.finished().then_some(4_000),
            needs: needs.iter().map(|&need| need.to_owned()).collect(),
            expected_ms: None,
            tail_ms: None,
        }
    }

    #[test]
    fn the_finish_follows_the_longest_chain_and_needs_every_usual_time() {
        use JobState::{Passed, Queued, Running, Waiting};

        let timed = |name, state, needs: &[&str], expected_ms, tail_ms| HeaderJob {
            expected_ms,
            tail_ms,
            ..job(name, "CI", state, needs)
        };
        let chain = |running, queued| {
            vec![
                timed("changes", Passed, &[], None, None),
                timed("test", Running, &["changes"], running, None),
                timed("lint", Running, &["changes"], Some(5_000), None),
                timed("ok", Queued, &["test", "lint"], queued, Some(1_000)),
            ]
        };
        // every job of `chain` started at 1_000
        let cases = [
            (chain(Some(20_000), Some(2_000)), Some(Finish::In(14_000))),
            (chain(Some(2_000), Some(2_000)), Some(Finish::In(3_000))),
            (chain(Some(20_000), None), Some(Finish::Unknown)),
            (
                vec![timed("deploy", Waiting, &[], Some(1_000), None)],
                Some(Finish::Unknown),
            ),
            (vec![timed("test", Passed, &[], None, None)], None),
        ];

        for (jobs, want) in cases {
            assert_eq!(finish(&jobs, 10_000), want, "{jobs:?}");
        }
    }

    #[test]
    fn the_mark_shows_the_worst_state_and_the_jobs_done() {
        use JobState::{Failed, Passed, Queued, Running, Skipped};

        let cases = [
            (vec![Passed, Skipped], CiState::Passed, "2/2"),
            (vec![Passed, Running, Queued], CiState::Running, "1/3"),
            (vec![Passed, Queued], CiState::Waiting, "1/2"),
            (vec![Running, Failed], CiState::Failed, "1/2"),
        ];

        for (states, state, label) in cases {
            let checks = HeaderChecks {
                passed: 0,
                pending: 0,
                failing: Vec::new(),
                jobs: states
                    .iter()
                    .map(|&state| job("a", "CI", state, &[]))
                    .collect(),
            };
            let mark = CiMark::of_checks(&checks);

            assert_eq!(
                (mark.state, mark.label().as_deref()),
                (state, Some(label)),
                "{states:?}"
            );
        }
    }

    #[test]
    fn jobs_sit_in_columns_after_what_they_need() {
        use JobState::{Passed, Queued, Running};

        let jobs = [
            job("changes", "CI", Passed, &[]),
            job("ok", "CI", Queued, &["test", "lint"]),
            job("test", "CI", Running, &["changes"]),
            job("lint", "CI", Passed, &["changes"]),
            job("scan", "Security", Passed, &[]),
        ];

        let shown: Vec<_> = job_groups(&jobs, 9_000)
            .into_iter()
            .map(|group| {
                let columns: Vec<String> = group
                    .columns
                    .iter()
                    .map(|column| {
                        column
                            .iter()
                            .map(|job| job.name.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect();

                (
                    group.workflow,
                    columns,
                    group.done,
                    group.total,
                    group.elapsed_ms,
                )
            })
            .collect();

        assert_eq!(
            shown,
            [
                (
                    "CI",
                    vec![
                        "changes".to_owned(),
                        "test lint".to_owned(),
                        "ok".to_owned()
                    ],
                    2,
                    4,
                    Some(8_000)
                ),
                ("Security", vec!["scan".to_owned()], 1, 1, Some(3_000)),
            ]
        );
    }

    #[test]
    fn a_passed_workflow_starts_closed_until_opened_by_hand() {
        let jobs = [
            job("fmt", "lint", JobState::Passed, &[]),
            job("docs", "lint", JobState::Skipped, &[]),
            job("test", "ci", JobState::Failed, &[]),
        ];
        let groups = job_groups(&jobs, 0);
        let mut folds = Folds::default();
        let open = |folds: &Folds| {
            groups
                .iter()
                .map(|group| folds.is_open("app", group, false))
                .collect::<Vec<_>>()
        };
        let before = open(&folds);

        folds.set("app".to_owned(), "lint".to_owned(), true);

        assert_eq!(
            (before, open(&folds)),
            (vec![false, true], vec![true, true])
        );
    }

    #[test]
    fn a_passed_workflow_of_a_cut_list_starts_open() {
        let jobs = [job("fmt", "lint", JobState::Passed, &[])];

        assert!(Folds::default().is_open("app", &job_groups(&jobs, 0)[0], true));
    }

    #[test]
    fn skipped_jobs_are_left_out_of_the_passed_count() {
        let jobs = [
            job("a", "ci", JobState::Passed, &[]),
            job("b", "ci", JobState::Running, &[]),
            job("c", "ci", JobState::Skipped, &[]),
        ];

        assert_eq!(passed_words(&jobs, true), "1/2+ passed");
    }
}
