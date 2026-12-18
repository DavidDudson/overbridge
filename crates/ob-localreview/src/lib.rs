//! The agent's local-review marks, `local-review ready|risk|clear`, as library code for the `local_review_*` tools: the mark on a
//! workspace record in `state.json` that lists the work in the user's Local review tab. There is no CLI subcommand; the MCP
//! server calls [`run`]. A reply carries what the command wrote to stderr and how it exited.

mod failure;
mod mark;
mod rules;

use std::path::Path;

use ob_git::{Backends, CliGit, Git, GitRead};

use crate::failure::Failure;
use crate::rules::RiskRequest;

const USAGE: &str = "usage: overbridge local-review ready --summary \"<one line>\" | local-review risk --file <path> [--lines a-b] --why \"<one line>\" [--repo r] | local-review clear";

/// Where the command runs.
#[derive(Debug, Clone, Copy)]
pub struct Env<'path> {
    /// The workspaces root: a worktree is `<root>/<workspace>/<repo>`.
    pub root: &'path Path,
    /// The folder holding `state.json` and its lock.
    pub meta: &'path Path,
    /// The workspace the process is bound to.
    pub name: Option<&'path str>,
    /// The time now, in milliseconds since the epoch.
    pub now_ms: u64,
}

/// What the command printed and how it exited.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// The exit code.
    pub code: i32,
    /// What it writes to stdout.
    pub stdout: String,
    /// What it writes to stderr.
    pub stderr: String,
}

impl Reply {
    fn done(line: &str) -> Self {
        Self {
            code: 0,
            stdout: String::new(),
            stderr: format!("{line}\n"),
        }
    }

    fn failed(failure: &Failure) -> Self {
        Self {
            code: 1,
            stdout: String::new(),
            stderr: format!("overbridge: {}\n", failure.0),
        }
    }
}

/// The flags of one call, each given once with a value.
#[derive(Debug, Default)]
struct Flags<'text> {
    ws: Option<&'text str>,
    summary: Option<&'text str>,
    request: RiskRequest<'text>,
}

/// Node's `parseArgs` words for an option with no value.
fn ambiguous(name: &str) -> Failure {
    Failure(format!(
        "Option '--{name}' argument is ambiguous.\nDid you forget to specify the option argument for '--{name}'?\nTo specify an option argument starting with a dash use '--{name}=-XYZ'."
    ))
}

fn parse_flags(words: &[String]) -> Result<Flags<'_>, Failure> {
    let mut flags = Flags::default();
    let mut rest = words.iter();

    while let Some(word) = rest.next() {
        let (name, inline) = match word.strip_prefix("--") {
            Some(body) => body
                .split_once('=')
                .map_or((body, None), |(key, value)| (key, Some(value))),
            None => return Err(USAGE.into()),
        };
        let known = matches!(name, "ws" | "summary" | "file" | "lines" | "why" | "repo");

        if !known {
            return Err(format!(
                "Unknown option '--{name}'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--{name}\""
            )
            .into());
        }
        let value = match inline {
            Some(value) => value,
            None => rest
                .next()
                .map(String::as_str)
                .filter(|next| !next.starts_with('-'))
                .ok_or_else(|| ambiguous(name))?,
        };
        let slot = match name {
            "ws" => &mut flags.ws,
            "summary" => &mut flags.summary,
            "file" => &mut flags.request.file,
            "lines" => &mut flags.request.lines,
            "why" => &mut flags.request.why,
            "repo" => &mut flags.request.repo,
            _ => return Err(USAGE.into()),
        };
        *slot = Some(value);
    }

    Ok(flags)
}

/// `argv` is `["local-review", <verb>, <flags>...]`. Git reads run in process.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Reply {
    run_with(argv, env, &Git::new(Backends::default(), CliGit::default()))
}

/// [`run`] over any git, so a test can say what each worktree holds.
#[must_use]
pub(crate) fn run_with(argv: &[String], env: &Env<'_>, git: &impl GitRead) -> Reply {
    let words = argv.get(1..).unwrap_or_default();
    let outcome = match words.split_first() {
        Some((verb, flags)) => parse_flags(flags).and_then(|parsed| match verb.as_str() {
            "ready" => mark::ready(env, git, parsed.ws, parsed.summary),
            "risk" => mark::risk(env, git, parsed.ws, &parsed.request),
            "clear" => mark::clear(env, parsed.ws),
            _ => Err(USAGE.into()),
        }),
        None => Err(USAGE.into()),
    };

    outcome.map_or_else(|failure| Reply::failed(&failure), |line| Reply::done(&line))
}
