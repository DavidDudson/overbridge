//! `ci logs`: the failing step output of each failed check of a PR, or of one run.

use std::collections::HashSet;
use std::fmt::Write as _;

use ob_cli::{Env, Git};
use ob_gh::{CheckBucket, CheckRow, CiRuns, LogTarget};

use super::{DEFAULT_TAIL, Host, Reply, refuse, slug_for_run, tail_of, target_of};
use crate::pr_target::{Flags, Target};
use crate::{Exit, Io};
use ob_gh::{Hint, render_hinted};

/// Failed jobs shown at once.
pub(super) const MAX_JOBS: usize = 5;

/// What one log is shown as.
struct Shown<'name> {
    label: String,
    tail: usize,
    hint: Hint<'name>,
    check: &'name dyn Fn(&str) -> String,
    runs: CiRuns,
}

/// One log as lines of `out`; 1 when the read failed.
fn show(reply: &Reply, shown: &Shown<'_>, out: &mut String) -> i32 {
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

/// The log of one run or job.
pub(super) fn one_log(
    host: &dyn Host,
    slug: &str,
    target: &LogTarget,
    tail: usize,
) -> (String, i32) {
    let (label, run) = match target {
        LogTarget::Run(run) => (format!("run {run}"), Some(run.as_str())),
        LogTarget::Job(job) => (format!("job {job}"), None),
    };
    let shown = Shown {
        label,
        tail,
        hint: Hint { pr: None, run },
        check: &|job| job.to_owned(),
        runs: host.runs(),
    };
    let mut out = String::new();
    let code = show(&host.log(slug, target), &shown, &mut out);

    (out, code)
}

/// The one log `--run` or `--job` names, or why the flags do not name one.
fn named_log(flags: &Flags) -> Result<Option<LogTarget>, &'static str> {
    let numeric = |id: &str| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit());

    match (
        flags.value("--run"),
        flags.value("--job"),
        flags.pr.as_ref(),
    ) {
        (None, None, _) => Ok(None),
        (Some(run), None, None) if numeric(run) => Ok(Some(LogTarget::Run(run.to_owned()))),
        (None, Some(job), None) if numeric(job) => Ok(Some(LogTarget::Job(job.to_owned()))),
        (Some(_), None, _) => Err("--run takes a run id and excludes --pr"),
        (None, Some(_), _) => Err("--job takes a job id and excludes --pr"),
        (Some(_), Some(_), _) => Err("give one of --run and --job"),
    }
}

/// The text of `ci logs` for one run or job, or for each failed check of `target`, and the exit code: 1 when a read failed.
pub(super) fn logs_with(
    host: &dyn Host,
    target: &Target,
    wanted: Option<&LogTarget>,
    tail: usize,
) -> (String, i32) {
    if let Some(one) = wanted {
        return one_log(host, &target.slug, one, tail);
    }
    let rows = match host.rows(target) {
        Ok(read) => read,
        Err(why) => return (format!("could not read the PR's checks: {}\n", why.0), 1),
    };

    render_failed(&rows, target.pr, tail, host.runs(), &|wanted| {
        host.log(&target.slug, wanted)
    })
}

pub(super) fn render_failed(
    rows: &[CheckRow],
    pr: u64,
    tail: usize,
    runs: CiRuns,
    fetch: &dyn Fn(&LogTarget) -> Reply,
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

        code = code.max(show(&fetch(&log_target), &shown, &mut out));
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

/// `ci logs` over `flags`.
pub(super) fn command(
    env: &Env,
    git: &dyn Git,
    host: &dyn Host,
    flags: &Flags,
    io: &mut Io<'_>,
) -> Exit {
    let tail = match flags.value("--tail") {
        None => DEFAULT_TAIL,
        Some(text) => match tail_of(text) {
            Some(lines) => lines,
            None => return refuse(io, &format!("--tail takes a number of lines, not '{text}'")),
        },
    };
    let wanted = match named_log(flags) {
        Ok(wanted) => wanted,
        Err(why) => return refuse(io, why),
    };
    let (text, code) = if let Some(one) = wanted {
        match slug_for_run(env, flags) {
            Ok(slug) => one_log(host, &slug, &one, tail),
            Err(refusal) => return refuse(io, &refusal.0),
        }
    } else {
        match target_of(env, git, flags, io) {
            Ok(target) => logs_with(host, &target, None, tail),
            Err(exit) => return exit,
        }
    };

    match io.out.write_all(text.as_bytes()) {
        Ok(()) => Exit::Code(code),
        Err(_) => Exit::Code(1),
    }
}
