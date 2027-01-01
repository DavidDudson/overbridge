//! `ci logs`: the failing step output of each failed check of a PR, or of one run.

use ob_cli::{Env, Git};
use ob_forge::{DEFAULT_TAIL, Shown, render_failed, show_log};
use ob_forge::{Hint, LogTarget};

use super::{Host, refuse, slug_for_run, tail_of, target_of};
use crate::pr_target::{Flags, Target};
use crate::{Exit, Io};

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
    let code = show_log(&host.log(slug, target), &shown, &mut out);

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
