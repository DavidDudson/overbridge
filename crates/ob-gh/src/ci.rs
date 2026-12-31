//! What a CI provider answers in: a run's failing step output, how it is shown, and the port that reads and reruns runs.

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::Group;
use serde::{Deserialize, Serialize};

use crate::checks::RunIds;
use crate::context::LogTarget;

/// Steps shown in one reply.
const MAX_SECTIONS: usize = 6;
/// How long one `gh` read may run.
const GH_LIMIT: Duration = Duration::from_secs(60);

/// Reads one log; see [`CiRuns::log`].
pub type ReadLog = fn(
    meta: &Path,
    slug: &str,
    target: &LogTarget,
    pause: &dyn Fn() -> Option<String>,
) -> Result<Fetched, LogError>;

/// The runs of one CI provider, read and rerun through `gh`.
#[derive(Debug, Clone, Copy)]
pub struct CiRuns {
    /// The ids in a check's link; none for a check the provider did not run.
    pub ids: fn(&str) -> Option<RunIds>,
    /// The failing step output of a job or run, cached under `meta`, unless `pause` says why GitHub may not be called.
    pub log: ReadLog,
    /// The `gh` words that rerun the job, else the run's failed jobs.
    pub rerun: fn(&RunIds) -> Vec<String>,
    /// The `gh` words that list the runs of one commit of `slug`.
    pub commit_runs: fn(slug: &str, sha: &str) -> Vec<String>,
    /// The ids of the failed runs in that list's reply; none when it cannot be read.
    pub failed_runs: fn(&str) -> Option<Vec<String>>,
}

/// One failing step of a log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Section {
    pub job: String,
    pub step: String,
    /// The last lines of the step, cleaned.
    pub lines: Vec<String>,
    /// Lines the step had before the cut.
    pub total: usize,
}

/// The text `ci logs` prints for sections: step header, then the last `tail` lines of each.
#[must_use]
pub fn render_sections(sections: &[Section], tail: usize) -> String {
    let mut blocks: Vec<String> = sections
        .iter()
        .take(MAX_SECTIONS)
        .map(|section| {
            let shown = section
                .lines
                .get(section.lines.len().saturating_sub(tail)..)
                .unwrap_or_default();
            let cut = if section.total > shown.len() {
                format!("last {} of {} lines", shown.len(), section.total)
            } else {
                format!("{} lines", shown.len())
            };
            let mut named = Vec::new();

            if !section.job.is_empty() {
                named.push(format!("job '{}'", section.job));
            }
            if !section.step.is_empty() && section.step != "UNKNOWN STEP" {
                named.push(format!("step '{}'", section.step));
            }
            let title = if named.is_empty() {
                "log".to_owned()
            } else {
                named.join(", ")
            };

            format!("== {title} ({cut})\n{}", shown.join("\n"))
        })
        .collect();

    if sections.len() > MAX_SECTIONS {
        blocks.push(format!(
            "({} more failing steps not shown)",
            sections.len().saturating_sub(MAX_SECTIONS)
        ));
    }

    blocks.join("\n\n")
}

/// What one `gh` run printed.
#[derive(Debug)]
pub struct GhOut {
    pub ok: bool,
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// `gh <args>` (in `dir`, when given) with both streams kept; one that cannot start or runs past the limit is a failure.
#[must_use]
pub fn gh_run(dir: Option<&Path>, args: &[&str]) -> GhOut {
    gh_run_within(dir, args, GH_LIMIT)
}

/// `gh_run` with its own limit, for a call that moves files.
#[must_use]
pub fn gh_run_within(dir: Option<&Path>, args: &[&str], limit: Duration) -> GhOut {
    let failed = |stderr: String| GhOut {
        ok: false,
        code: None,
        stdout: String::new(),
        stderr,
    };
    let mut command = Command::new("gh");

    command.args(args);
    if let Some(folder) = dir {
        command.current_dir(folder);
    }
    let done = match ob_spawn::run(&mut command, &[], limit, Group::Shared) {
        Ok(done) => done,
        Err(error) => return failed(error.to_string()),
    };
    let (stdout, stderr) = (
        String::from_utf8_lossy(&done.stdout).into_owned(),
        String::from_utf8_lossy(&done.stderr).into_owned(),
    );

    if done.timed_out {
        return failed("gh timed out".to_owned());
    }
    ob_meter::gh::ran(args, (!done.status.success()).then_some(stderr.as_str()));
    GhOut {
        ok: done.status.success(),
        code: done.status.code(),
        stdout,
        stderr,
    }
}

/// Why a log could not be read, worded as `gh` worded it, and whether GitHub is rate limiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogError {
    pub reason: String,
    pub paused: bool,
}

/// A log read and how it was served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    pub sections: Vec<Section>,
    /// It came from the cache.
    pub cached: bool,
    /// The run is still going: nothing was stored.
    pub live: bool,
    pub conclusion: Option<String>,
}

/// What `ci logs` says to run to rerun the failure it printed.
#[derive(Debug, Clone, Copy, Default)]
pub struct Hint<'name> {
    /// The PR the failure belongs to.
    pub pr: Option<u64>,
    /// The run, when there is no PR.
    pub run: Option<&'name str>,
}

/// `render_sections` and the rerun hint: a `ci rerun` per failed job when the PR is known (`check_of` names the check of a job), else the run's own rerun command (`rerun`).
#[must_use]
pub fn render_hinted(
    sections: &[Section],
    tail: usize,
    hint: Hint<'_>,
    check_of: &dyn Fn(&str) -> String,
    rerun: fn(&RunIds) -> Vec<String>,
) -> String {
    let body = render_sections(sections, tail);
    let mut jobs: Vec<&str> = Vec::new();

    for section in sections {
        if !section.job.is_empty() && !jobs.contains(&section.job.as_str()) {
            jobs.push(&section.job);
        }
    }
    let text = match (hint.pr, hint.run) {
        (Some(pr), _) if !jobs.is_empty() => jobs
            .iter()
            .map(|job| {
                format!(
                    "overbridge ci rerun --pr {pr} --check {}",
                    serde_json::to_string(&check_of(job)).unwrap_or_default()
                )
            })
            .collect::<Vec<_>>()
            .join("\n       "),
        (_, Some(run)) => format!(
            "gh {}",
            rerun(&RunIds {
                run: run.to_owned(),
                job: None,
            })
            .join(" ")
        ),
        _ => return body,
    };

    format!("{body}\n\nrerun (only if the log looks like infrastructure, not your change): {text}")
}
