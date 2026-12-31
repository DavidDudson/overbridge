//! The CI jobs of this machine's branches, one row per job attempt in `<meta>/ci-jobs/jobs.jsonl`, and the usual time of
//! each job, derived from them into `<meta>/ci-durations.json`.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde::{Deserialize, Serialize};

/// Past this the older half is dropped.
pub const CI_JOBS_MAX_BYTES: u64 = 32 * 1024 * 1024;

const DURATIONS: &str = "ci-durations.json";
const KEPT: usize = 20;

/// One attempt of one job, with what it belongs to, so it can be priced after the workspace is gone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    pub repo: String,
    pub slug: String,
    pub ws: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
    pub branch: String,
    pub run: u64,
    pub job: u64,
    pub workflow: String,
    pub name: String,
    pub labels: Vec<String>,
    pub attempt: u64,
    /// Epoch ms; unset for a job that never started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_ms: Option<u64>,
    /// GitHub's conclusion, such as `success` or `cancelled`.
    pub result: String,
    /// Whether the repo is private, which decides a standard runner's size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private: Option<bool>,
}

/// A re-run of part of a run lists the jobs it did not run again under new ids with the same times.
type Key = (u64, String, Option<u64>, Option<u64>);

impl Job {
    fn key(&self) -> Key {
        (self.run, self.name.clone(), self.started_ms, self.ended_ms)
    }

    /// The time a passed or skipped job took; a skip takes none.
    fn took(&self) -> Option<(u64, u64)> {
        let ended = self.ended_ms?;
        let took = match self.result.as_str() {
            "skipped" => 0,
            "success" | "neutral" => ended
                .checked_sub(self.started_ms?)
                .filter(|took| *took > 0)?,
            _ => return None,
        };

        Some((ended, took))
    }
}

#[must_use]
pub fn path(meta: &Path) -> PathBuf {
    meta.join("ci-jobs").join("jobs.jsonl")
}

/// The kept rows, oldest first. A line that cannot be read is left out.
#[must_use]
pub fn read(meta: &Path) -> Vec<Job> {
    std::fs::read_to_string(path(meta))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// Appends the jobs not yet kept, adds their times to the usual ones, and returns them.
///
/// # Errors
/// Returns the I/O error when the rows cannot be written.
pub fn append(meta: &Path, jobs: Vec<Job>, max_bytes: u64) -> io::Result<Vec<Job>> {
    if jobs.is_empty() {
        return Ok(jobs);
    }
    let mut seen: BTreeSet<Key> = read(meta).iter().map(Job::key).collect();
    let new: Vec<Job> = jobs
        .into_iter()
        .filter(|job| seen.insert(job.key()))
        .collect();
    let lines = new
        .iter()
        .map(|job| serde_json::to_string(job).map(|line| line + "\n"))
        .collect::<Result<String, _>>()?;

    if !lines.is_empty() {
        crate::append_lines(&path(meta), &lines, max_bytes)?;
        keep_times(meta, &new);
    }

    Ok(new)
}

/// Each job's passed and skipped runs, a skip taking 0, as `(finished at, took)` in ms, oldest first.
type Runs = Vec<(u64, u64)>;
/// Workflow, then job.
type Workflows = BTreeMap<String, BTreeMap<String, Runs>>;
/// Repo, then its workflows.
type Times = BTreeMap<String, Workflows>;

/// The usual time of each job, by workflow and then job.
pub type Usual = BTreeMap<String, BTreeMap<String, u64>>;

fn with_run(mut held: Workflows, job: &Job) -> Workflows {
    let Some(run) = job.took() else {
        return held;
    };
    let runs = held
        .entry(job.workflow.clone())
        .or_default()
        .entry(job.name.clone())
        .or_default();

    if let Err(at) = runs.binary_search(&run) {
        runs.insert(at, run);
        runs.drain(..runs.len().saturating_sub(KEPT));
    }

    held
}

/// A failed write only loses history.
fn keep_times(meta: &Path, jobs: &[Job]) {
    update_json(
        &meta.join(DURATIONS),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        Times::new,
        |times: &mut Times| {
            for job in jobs {
                let held = times.remove(&job.repo).unwrap_or_default();
                times.insert(job.repo.clone(), with_run(held, job));
            }

            Ok::<(), io::Error>(())
        },
    )
    .unwrap_or(());
}

/// The median time of the runs that were not skipped; 0 when every run was.
fn median(runs: &[(u64, u64)]) -> Option<u64> {
    let mut took: Vec<u64> = runs
        .iter()
        .map(|(_, took)| *took)
        .filter(|took| *took > 0)
        .collect();
    took.sort_unstable();

    if took.is_empty() {
        return (!runs.is_empty()).then_some(0);
    }

    let upper = *took.get(took.len() / 2)?;
    let lower = *took.get(took.len().saturating_sub(1) / 2)?;

    Some(lower.midpoint(upper))
}

/// The usual times of `repo`'s jobs.
#[must_use]
pub fn usual(meta: &Path, repo: &str) -> Usual {
    let workflows = std::fs::read(meta.join(DURATIONS))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Times>(&bytes).ok())
        .and_then(|mut times| times.remove(repo))
        .unwrap_or_default();

    workflows
        .into_iter()
        .map(|(workflow, jobs)| {
            let times = jobs
                .into_iter()
                .filter_map(|(job, runs)| Some((job, median(&runs)?)))
                .collect();

            (workflow, times)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{CI_JOBS_MAX_BYTES, Job, append, read, usual};

    fn job(id: u64, name: &str, result: &str, started: u64, took: u64) -> Job {
        Job {
            repo: "app".to_owned(),
            slug: "o/app".to_owned(),
            ws: "w1".to_owned(),
            pr: Some(14),
            branch: "12-x".to_owned(),
            run: 9,
            job: id,
            workflow: "CI".to_owned(),
            name: name.to_owned(),
            labels: vec!["ubuntu-latest".to_owned()],
            attempt: 1,
            started_ms: Some(started),
            ended_ms: Some(started.saturating_add(took)),
            result: result.to_owned(),
            private: None,
        }
    }

    #[test]
    fn a_job_listed_again_is_kept_once() {
        let meta = tempfile::tempdir().unwrap();
        let first = job(1, "test", "failure", 1_000, 50);
        let rerun = job(3, "test", "success", 2_000, 60);

        append(meta.path(), vec![first.clone()], CI_JOBS_MAX_BYTES).unwrap();
        let copied = Job {
            job: 2,
            attempt: 2,
            ..first.clone()
        };
        let new = append(meta.path(), vec![copied, rerun.clone()], CI_JOBS_MAX_BYTES).unwrap();

        assert_eq!(new, vec![rerun.clone()]);
        assert_eq!(read(meta.path()), vec![first, rerun]);
    }

    #[test]
    fn the_usual_time_is_the_median_of_passed_runs_skips_aside() {
        let meta = tempfile::tempdir().unwrap();

        append(
            meta.path(),
            vec![
                job(1, "test", "success", 1_000, 10_000),
                job(2, "lint", "failure", 1_000, 50_000),
                job(3, "test", "neutral", 2_000, 30_000),
                job(4, "test", "success", 3_000, 40_000),
                job(5, "test", "skipped", 4_000, 0),
                job(6, "docs", "skipped", 4_000, 0),
            ],
            CI_JOBS_MAX_BYTES,
        )
        .unwrap();
        let got = usual(meta.path(), "app");

        assert_eq!(got["CI"].get("test"), Some(&30_000));
        assert_eq!(got["CI"].get("lint"), None);
        assert_eq!(got["CI"].get("docs"), Some(&0));
        assert!(usual(meta.path(), "other").is_empty());
    }
}
