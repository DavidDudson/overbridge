//! How the failing step output of a PR's failed checks is shown.

use std::collections::HashSet;
use std::fmt::Write as _;

use crate::checks::{CheckBucket, CheckRow};
use crate::ci::{CiRuns, Hint, LogReply, render_hinted};
use crate::context::LogTarget;

/// Lines of each failing step printed unless a `--tail` says otherwise.
pub const DEFAULT_TAIL: usize = 40;

/// Failed jobs shown at once.
pub const MAX_JOBS: usize = 5;

/// What one log is shown as.
#[expect(missing_debug_implementations, reason = "it borrows a closure")]
pub struct Shown<'name> {
    pub label: String,
    pub tail: usize,
    pub hint: Hint<'name>,
    pub check: &'name dyn Fn(&str) -> String,
    pub runs: CiRuns,
}

/// One log as lines of `out`; 1 when the read failed.
pub fn show_log(reply: &LogReply, shown: &Shown<'_>, out: &mut String) -> i32 {
    let found = match reply {
        Ok(found) => found,
        Err(error) => {
            let limited = if error.paused {
                "GitHub is rate limited, "
            } else {
                ""
            };

            writeln!(out, "{}: {limited}{}", shown.label, error.reason).unwrap_or_default();

            return 1;
        }
    };
    let how = if found.cached {
        "cached"
    } else if found.live {
        "live, run not finished"
    } else {
        "fetched"
    };

    if found.sections.is_empty() {
        let state = found.conclusion.as_deref().unwrap_or(how);

        writeln!(out, "{}: no failed step output ({state})", shown.label).unwrap_or_default();

        return 0;
    }
    let text = render_hinted(
        &found.sections,
        shown.tail,
        shown.hint,
        shown.check,
        shown.runs.rerun,
    );

    writeln!(out, "{} [{how}]\n{text}", shown.label).unwrap_or_default();

    0
}

/// The failing step output of each failed check in `rows`, and the exit code.
#[must_use]
pub fn render_failed(
    rows: &[CheckRow],
    pr: u64,
    tail: usize,
    runs: CiRuns,
    fetch: &dyn Fn(&LogTarget) -> LogReply,
) -> (String, i32) {
    let bad: Vec<_> = rows
        .iter()
        .filter(|row| matches!(row.bucket, CheckBucket::Fail | CheckBucket::Cancel))
        .collect();
    let pending = rows
        .iter()
        .filter(|row| row.bucket == CheckBucket::Pending)
        .count();
    let mut out = String::new();

    if bad.is_empty() {
        if pending > 0 {
            writeln!(out, "{pending} checks still running, none failed yet").unwrap_or_default();
        } else {
            out.push_str("no failed checks\n");
        }

        return (out, 0);
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut code = 0;

    for row in bad {
        let Some(ids) = (runs.ids)(&row.link) else {
            let link = if row.link.is_empty() {
                "no link"
            } else {
                &row.link
            };

            writeln!(
                out,
                "check '{}' has no GitHub Actions job: {link}",
                row.name
            )
            .unwrap_or_default();
            continue;
        };
        let key = ids.job.clone().unwrap_or_else(|| format!("run{}", ids.run));

        // a job already read, or past the cap, is counted and skipped
        if !seen.insert(key) || seen.len() > MAX_JOBS {
            continue;
        }
        let log_target = LogTarget::from(&ids);
        let name = row.name.clone();
        let shown = Shown {
            label: format!("check '{}'", row.name),
            tail,
            hint: Hint {
                pr: Some(pr),
                run: Some(&ids.run),
            },
            check: &|_| name.clone(),
            runs,
        };

        code = code.max(show_log(&fetch(&log_target), &shown, &mut out));
    }

    if seen.len() > MAX_JOBS {
        writeln!(
            out,
            "({} more failed checks not shown. Pass --run <id> for one)",
            seen.len().saturating_sub(MAX_JOBS)
        )
        .unwrap_or_default();
    }

    (out, code)
}
