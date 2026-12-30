//! How long each CI job took before, kept in `<meta>/ci-durations.json`.

use std::collections::BTreeMap;
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, update_json};
use serde_json::Value;

const FILE: &str = "ci-durations.json";
const KEPT: usize = 20;

/// Each job's passed and skipped runs, a skip taking 0, as `(finished at, took)` in ms, oldest first.
type Runs = Vec<(u64, u64)>;
/// Workflow, then job.
type Workflows = BTreeMap<String, BTreeMap<String, Runs>>;
/// Repo, then its workflows.
type Store = BTreeMap<String, Workflows>;

/// The usual time of each job, by workflow and then job.
pub(crate) type Usual = BTreeMap<String, BTreeMap<String, u64>>;

fn stamp(check: &Value, key: &str) -> Option<u64> {
    let text = check.get(key)?.as_str()?;
    let at: jiff::Timestamp = text.parse().ok()?;

    u64::try_from(at.as_millisecond()).ok()
}

/// The passed and skipped runs among `checks`, as `(workflow, job, (finished at, took))`.
fn passed(checks: &[Value]) -> impl Iterator<Item = (&str, &str, (u64, u64))> {
    checks.iter().filter_map(|check| {
        let text = |key: &str| check.get(key).and_then(Value::as_str);
        let name = text("name")?;
        let ended = stamp(check, "completedAt")?;
        let took = match text("conclusion")? {
            "SKIPPED" => 0,
            "SUCCESS" | "NEUTRAL" => ended
                .checked_sub(stamp(check, "startedAt")?)
                .filter(|took| *took > 0)?,
            _ => return None,
        };

        Some((
            text("workflowName").unwrap_or_default(),
            name,
            (ended, took),
        ))
    })
}

/// `held` with the runs of `checks` it has not seen.
fn with_runs(held: &Workflows, checks: &[Value]) -> Workflows {
    passed(checks).fold(held.clone(), |mut all, (workflow, job, run)| {
        let runs = all
            .entry(workflow.to_owned())
            .or_default()
            .entry(job.to_owned())
            .or_default();

        if let Err(at) = runs.binary_search(&run) {
            runs.insert(at, run);
            runs.drain(..runs.len().saturating_sub(KEPT));
        }

        all
    })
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

fn usual(workflows: &Workflows) -> Usual {
    workflows
        .iter()
        .map(|(workflow, jobs)| {
            let times = jobs
                .iter()
                .filter_map(|(job, runs)| Some((job.clone(), median(runs)?)))
                .collect();

            (workflow.clone(), times)
        })
        .collect()
}

fn read(meta: &Path) -> Store {
    std::fs::read(meta.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

/// Records the runs of `checks` and returns the usual times of `repo`'s jobs. A failed write only
/// loses history.
pub(crate) fn keep(meta: &Path, repo: &str, checks: &[Value]) -> Usual {
    let held = read(meta).remove(repo).unwrap_or_default();
    let next = with_runs(&held, checks);

    if next != held {
        update_json(
            &meta.join(FILE),
            (&meta.join("state.lock"), LockPolicy::default()),
            &SystemPace,
            Store::new,
            |store: &mut Store| {
                let merged = with_runs(&store.remove(repo).unwrap_or_default(), checks);
                store.insert(repo.to_owned(), merged);

                Ok::<(), std::io::Error>(())
            },
        )
        .unwrap_or(());
    }

    usual(&next)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::keep;

    fn run(job: &str, conclusion: &str, minute: u8, seconds: u8) -> Value {
        json!({
            "name": job, "workflowName": "CI", "conclusion": conclusion,
            "startedAt": format!("2026-01-01T00:{minute:02}:00Z"),
            "completedAt": format!("2026-01-01T00:{minute:02}:{seconds:02}Z"),
        })
    }

    #[test]
    fn the_usual_time_is_the_median_of_passed_runs_seen_once_skips_aside() {
        let meta = tempfile::tempdir().unwrap();
        let first = [run("test", "SUCCESS", 1, 10), run("lint", "FAILURE", 1, 50)];

        keep(meta.path(), "app", &first);
        keep(meta.path(), "app", &first);
        let got = keep(
            meta.path(),
            "app",
            &[
                run("test", "NEUTRAL", 2, 30),
                run("test", "SUCCESS", 3, 40),
                run("test", "SKIPPED", 4, 0),
                run("docs", "SKIPPED", 4, 0),
            ],
        );

        assert_eq!(got["CI"].get("test"), Some(&30_000));
        assert_eq!(got["CI"].get("lint"), None);
        assert_eq!(got["CI"].get("docs"), Some(&0));
        assert!(keep(meta.path(), "other", &[]).is_empty());
    }
}
