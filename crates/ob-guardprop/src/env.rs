//! What a call knows, what it prints, and how a proposal is named by the start of its id.

use std::path::Path;

use crate::failure::Failure;
use crate::store::{Proposal, list};

pub(crate) const USAGE: &str = "usage: overbridge guard propose --why <text> [--patch <file> | --diff <text>]\n       overbridge guard draft <id> (--patch <file> | --diff <text>)\n       overbridge guard ls | show <id>\nuser only: overbridge guard apply <id> | reject <id>";

/// What a call knows about where it runs.
#[derive(Debug, Clone, Copy)]
pub struct Env<'env> {
    /// `<root>/.overbridge`.
    pub meta: &'env Path,
    /// The root `config.yml`.
    pub config_file: &'env Path,
    /// The time now, in milliseconds since the epoch.
    pub now_ms: i64,
    /// The workspace the caller is bound to, if any.
    pub ws: Option<&'env str>,
    /// Whether that workspace is an admin workspace.
    pub admin: bool,
    /// Whether an agent runs the call, rather than the user at a terminal.
    pub under_agent: bool,
    /// Whether stdin and stdout are a terminal the user can answer on.
    pub interactive: bool,
    /// Ask the user `question` and say whether they answered yes.
    pub confirm: fn(&str) -> bool,
    /// A new proposal id: 32 lowercase hex digits.
    pub new_id: fn() -> String,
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
    pub(crate) fn said(code: i32, text: &str) -> Self {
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

    pub(crate) fn thrown(message: &str) -> Self {
        Self::said(1, &format!("overbridge: overbridge guard: {message}"))
    }
}

/// The proposal `prefix` names, or the message to print.
pub(crate) fn find(env: &Env<'_>, prefix: Option<&str>) -> Result<Proposal, Failure> {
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
            "{prefix} matches {count} proposals. Give more of the id"
        ))),
    }
}
