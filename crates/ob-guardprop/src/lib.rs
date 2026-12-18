//! `overbridge guard` proposals in Rust: an agent says what the guard or root config should allow and why, an admin workspace drafts
//! a patch, and only the user applies it. The agent-facing words (`ls`, `show`, `propose`, `draft`) are library code for the
//! `guard_*` tools with no CLI subcommand; `apply` and `reject` are the user's, from a terminal.

mod failure;
mod patch;
mod store;
mod view;

use std::path::Path;

use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, list, read_config};
use crate::view::{describe, line};

const USAGE: &str = "usage: overbridge guard propose --why <text> [--patch <file> | --diff <text>]\n       overbridge guard draft <id> (--patch <file> | --diff <text>)\n       overbridge guard ls | show <id>\nuser only: overbridge guard apply <id> | reject <id>";

/// What a call knows about where it runs.
#[derive(Debug, Clone, Copy)]
pub struct Env<'env> {
    /// `<root>/.overbridge`.
    pub meta: &'env Path,
    /// The root `config.yml`.
    pub config_file: &'env Path,
    /// The time now, in milliseconds since the epoch.
    pub now_ms: i64,
}

/// What a command prints and how it exits.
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
    fn said(code: i32, text: &str) -> Self {
        let printed = if text.is_empty() {
            String::new()
        } else {
            format!("{text}\n")
        };

        if code == 0 {
            Self {
                code,
                stdout: printed,
                stderr: String::new(),
            }
        } else {
            Self {
                code,
                stdout: String::new(),
                stderr: printed,
            }
        }
    }

    fn thrown(message: &str) -> Self {
        Self::said(1, &format!("overbridge: overbridge guard: {message}"))
    }
}

/// The proposal `prefix` names, or the message to print.
fn find(env: &Env<'_>, prefix: Option<&str>) -> Result<Proposal, Failure> {
    let Some(prefix) = prefix.filter(|text| !text.is_empty()) else {
        return Err(Failure::new(USAGE));
    };
    let mut hits: Vec<Proposal> = list(env.meta)
        .into_iter()
        .filter(|found| found.id.starts_with(prefix))
        .collect();

    match hits.len() {
        0 => Err(Failure::new(format!("no proposal starts with {prefix}"))),
        1 => hits.pop().ok_or_else(|| Failure::new(USAGE)),
        count => Err(Failure::new(format!(
            "{prefix} matches {count} proposals: give more of the id"
        ))),
    }
}

fn ls(env: &Env<'_>) -> Reply {
    let open: Vec<String> = list(env.meta)
        .iter()
        .filter(|found| found.status.is_open())
        .map(|found| line(found, env.now_ms))
        .collect();

    Reply::said(
        0,
        &if open.is_empty() {
            "no open proposals".to_owned()
        } else {
            open.join("\n")
        },
    )
}

/// The diff the stored patch makes now, or the reason it no longer does; an unreadable config is the error.
fn shown_diff(env: &Env<'_>, found: &Proposal) -> Result<Option<String>, Failure> {
    let Some(patch) = found.patch.as_deref() else {
        return Ok(None);
    };
    let current = read_config(env.config_file)?;

    Ok(Some(match try_patch(&current, patch) {
        Ok(applied) => applied.diff,
        Err(reason) => format!("(this patch no longer applies: {})", reason.0),
    }))
}

fn show(env: &Env<'_>, prefix: Option<&str>) -> Reply {
    let found = match find(env, prefix) {
        Ok(found) => found,
        Err(failure) => return Reply::said(1, &failure.0),
    };

    match shown_diff(env, &found) {
        Ok(shown) => Reply::said(
            0,
            &describe(&found, shown.as_deref(), env.now_ms).join("\n"),
        ),
        Err(failure) => Reply::thrown(&failure.0),
    }
}

/// Run `overbridge guard <argv>`; none when this crate does not serve that word yet.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let (word, rest) = argv.split_first()?;

    match word.as_str() {
        "ls" => Some(ls(env)),
        "show" => Some(show(env, rest.first().map(String::as_str))),
        _ => None,
    }
}
