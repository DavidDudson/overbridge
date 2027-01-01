//! The `local-review ready|risk|status|clear` marks behind the `local_review_*` tools: the mark on a workspace record in `state.json` that lists the work in the user's Local review tab.
//!
//! The MCP server calls [`run`] in process; the only CLI subcommand is `local-review clear`, which the GUI starts.

mod failure;
mod listed;
mod mark;
mod rules;

use ob_shellview::Vocabulary;
use std::path::Path;

use ob_git::{Backends, CliGit, Git, GitRead};

use crate::failure::Failure;
pub use crate::listed::{Probe, Unlisted, review_row};
use crate::rules::RiskRequest;

const USAGE: &str = "usage: overbridge local-review ready --summary \"<one line>\" | local-review risk --file <path> [--lines a-b] --why \"<one line>\" [--repo r] | local-review status [--ws w] | local-review clear";

#[derive(Debug, Clone, Copy)]
pub struct Env<'path> {
    /// A worktree is `<root>/<workspace>/<repo>`.
    pub root: &'path Path,
    /// Holds `state.json` and its lock.
    pub meta: &'path Path,
    /// The workspace the process is bound to.
    pub name: Option<&'path str>,
    /// Milliseconds since the epoch.
    pub now_ms: u64,
    /// Whether a process is running.
    pub alive: fn(u32) -> bool,
    pub vocabulary: Vocabulary,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub code: i32,
    pub stdout: String,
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

    /// On stdout, which is what a tool call replies with.
    fn said(line: &str) -> Self {
        Self {
            code: 0,
            stdout: format!("{line}\n"),
            stderr: String::new(),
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

/// Each given once with a value.
#[derive(Debug, Default)]
struct Flags<'text> {
    ws: Option<&'text str>,
    since: Option<&'text str>,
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
        let known = matches!(
            name,
            "ws" | "since" | "summary" | "file" | "lines" | "why" | "repo"
        );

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
            "since" => &mut flags.since,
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

/// Any git, for tests.
#[must_use]
pub(crate) fn run_with(argv: &[String], env: &Env<'_>, git: &impl GitRead) -> Reply {
    let words = argv.get(1..).unwrap_or_default();
    let outcome = match words.split_first() {
        Some((verb, flags)) => parse_flags(flags).and_then(|parsed| match verb.as_str() {
            "ready" => {
                mark::ready(env, git, parsed.ws, parsed.summary).map(|line| Reply::said(&line))
            }
            "risk" => {
                mark::risk(env, git, parsed.ws, &parsed.request).map(|line| Reply::done(&line))
            }
            "status" => mark::status(env, git, parsed.ws).map(|line| Reply::said(&line)),
            "clear" => mark::clear(env, parsed.ws, parsed.since).map(|line| Reply::done(&line)),
            _ => Err(USAGE.into()),
        }),
        None => Err(USAGE.into()),
    };

    outcome.unwrap_or_else(|failure| Reply::failed(&failure))
}
