//! `overbridge ci rerun|logs|main`: rerun one failed check within the flake budget, print failing step output of
//! a PR's checks or a run, or print the stored default-branch CI.
//!
//! Reads and pauses sit behind [`Host`] for golden tests; [`real::Real`] asks the server, then `gh`.

mod logs;
mod main;
mod real;
mod rerun;
mod rows;
#[cfg(test)]
mod tests;

use std::path::Path;

use ob_cli::{Env, Git};
use ob_gh::{CheckRow, CiRuns, LogTarget};
use serde_json::Value;

use crate::gh::{claims, slug_of_dir};
use crate::pr_checks::report;
use crate::pr_target::{Flags, Refusal, parse_with, resolve};
use crate::{Exit, Io, Server};
use ob_gh::{Fetched, LogError};

const USAGE: &str = "usage: overbridge ci rerun [repo] [--pr n] --check <name>\n       overbridge ci logs [repo] [--pr n | --run id | --job id] [--failed] [--tail n]\n       overbridge ci main [repo] [--logs] [--tail n]";

/// Why nothing waits on CI: the watch wakes the workspace when it fails.
const NO_CI_WAIT: &str = "nothing waits on CI. Push, then stop. overbridge's watch brings the workspace back on a CI failure, conflict or review bot comment. To read the checks once, run `overbridge pr checks` (the `pr_checks` tool)";

/// Lines of each failing step `ci logs` prints unless `--tail` says otherwise.
const DEFAULT_TAIL: usize = 40;

/// Why a PR's checks could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Unreadable(pub(super) String);

/// One log read: how it was served, or why it failed.
pub(super) type Reply = Result<Fetched, LogError>;

/// What `ci` reads and does outside the process: the PR's checks, a rerun, a log, and the wait for GitHub to show a new attempt.
pub(super) trait Host {
    /// The PR's checks, or why they could not be read.
    fn rows(&self, target: &crate::pr_target::Target) -> Result<Vec<CheckRow>, Unreadable>;
    /// Whether `gh <args>` run in `dir` succeeded.
    fn gh_ok(&self, dir: &Path, args: &[&str]) -> bool;
    /// The failing step output of a job or run.
    fn log(&self, slug: &str, target: &LogTarget) -> Reply;
    /// Wait `millis`.
    fn pause(&self, millis: u64);
    /// The CI provider's run links and reruns.
    fn runs(&self) -> CiRuns;
}

#[must_use]
pub fn failed_log(
    view: &Value,
    pr: u64,
    runs: CiRuns,
    fetch: &dyn Fn(&LogTarget) -> Result<Fetched, LogError>,
) -> String {
    let head = view.get("headRefOid").and_then(Value::as_str);
    let (rows, _) = report(view, head.unwrap_or_default());

    logs::render_failed(&rows, pr, DEFAULT_TAIL, runs, fetch).0
}

/// `message` as `overbridge: <message>` on stderr and exit 1.
fn refuse(io: &mut Io<'_>, message: &str) -> Exit {
    writeln!(io.err, "overbridge: {message}").unwrap_or_default();

    Exit::Code(1)
}

/// `--tail` as JavaScript's `Number` reads it: a whole number above zero.
fn tail_of(text: &str) -> Option<usize> {
    let trimmed = text.trim();
    let number = if trimmed.is_empty() {
        0.0
    } else if let Some(hex) = trimmed
        .strip_prefix('0')
        .and_then(|rest| rest.strip_prefix(['x', 'X']))
    {
        u32::from_str_radix(hex, 16).map(f64::from).ok()?
    } else if trimmed
        .chars()
        .all(|part| part.is_ascii_digit() || matches!(part, '.' | 'e' | 'E' | '+' | '-'))
    {
        trimmed.parse::<f64>().ok()?
    } else {
        return None;
    };

    (number.fract() == 0.0 && number > 0.0 && number < 1e15)
        .then(|| format!("{number}").parse().ok())
        .flatten()
}

/// The `owner/name` of the repo `ci logs --run` or `--job` reads: the named repo of the workspace, its only one, or the working folder's.
fn slug_for_run(env: &Env, flags: &Flags) -> Result<String, Refusal> {
    let ws = flags.ws.as_deref().or(env.name.as_deref()).ok_or_else(|| {
        Refusal::new("not inside a workspace. Either cd into one or pass --ws <name>")
    })?;
    let held = claims(env, ws).ok_or_else(|| Refusal::new(format!("no workspace '{ws}'")))?;
    let names: Vec<&str> = held.iter().map(|(name, _, _)| name.as_str()).collect();
    let only = match names.as_slice() {
        [single] => Some(*single),
        _ => None,
    };
    let name = flags.repo.as_deref().or(only);

    if let Some(found) = name
        && !names.contains(&found)
    {
        return Err(Refusal::new(format!("{found} is not in {ws}")));
    }
    let dir = name.map_or_else(|| env.cwd.clone(), |found| env.root.join(ws).join(found));

    slug_of_dir(&dir).ok_or_else(|| {
        Refusal::new(name.map_or_else(
            || "name a repo: overbridge ci logs <repo> --run <id>".to_owned(),
            |found| format!("{found}'s origin is not a GitHub repo"),
        ))
    })
}

/// `ci` with its arguments after the command word.
pub(crate) fn run(
    env: &Env,
    git: &dyn Git,
    (server, runs): (&dyn Server, CiRuns),
    args: &[&str],
    io: &mut Io<'_>,
) -> Exit {
    let (sub, rest) = args
        .split_first()
        .map_or((None, args), |(sub, rest)| (Some(*sub), rest));

    if sub == Some("wait") {
        return refuse(io, NO_CI_WAIT);
    }
    let flags = match parse_with(
        rest,
        &["--failed", "--logs"],
        &["--check", "--run", "--job", "--tail"],
    ) {
        Ok(found) if found.surplus == 0 => found,
        Ok(_) => return refuse(io, USAGE),
        Err(refusal) => return refuse(io, &refusal.0),
    };
    let host = real::Real::new(server, env.meta(), runs);

    match sub {
        Some("rerun") => rerun::command(env, git, &host, &flags, io),
        Some("logs") => logs::command(env, git, &host, &flags, io),
        Some("main") => {
            let tail = flags.value("--tail").map_or(Some(DEFAULT_TAIL), tail_of);
            let Some(tail) = tail else {
                return refuse(io, "--tail takes a number of lines");
            };
            let ask = main::Ask {
                repo: flags.repo.as_deref(),
                logs: flags.has("--logs"),
                tail,
            };

            main::command(&env.meta(), &host, &ask, io)
        }
        _ => refuse(io, USAGE),
    }
}

/// Resolve the PR of `flags` or print why not.
fn target_of(
    env: &Env,
    git: &dyn Git,
    flags: &Flags,
    io: &mut Io<'_>,
) -> Result<crate::pr_target::Target, Exit> {
    resolve(env, git, flags).map_err(|refusal| refuse(io, &refusal.0))
}
