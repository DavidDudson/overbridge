//! `overbridge guard` proposals: the words this crate serves read the store under `<meta>/proposals`; `ls` and `show` are also the
//! user's terminal commands, and the agent tools answer them in process.

mod args;
mod caller;
mod decide;
mod env;
mod failure;
mod patch;
mod store;
mod view;
mod write;

use crate::env::find;
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, list, read_config};
use crate::view::{describe, line};

pub use crate::caller::{Caller, caller};
pub use crate::env::{Env, Reply};
pub use crate::store::random_id;

/// The words `ob` runs in Rust: the terminal forms of the served words.
pub const ROUTES: &[&[&str]] = &[
    &["guard", "ls"],
    &["guard", "show"],
    &["guard", "apply"],
    &["guard", "reject"],
    &["guard", "apply-shown"],
    &["guard", "reject-shown"],
    &["guard", "propose"],
    &["guard", "draft"],
];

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

/// The digest of the diff a person is shown for the proposal `prefix` names: a frontend sends it with `apply-shown` or `reject-shown`.
///
/// # Errors
/// The proposal is unknown or the root config cannot be read.
pub fn shown_digest(env: &Env<'_>, prefix: &str) -> Result<String, String> {
    let found = find(env, Some(prefix)).map_err(|failure| failure.0)?;
    let diff = shown_diff(env, &found).map_err(|failure| failure.0)?;

    Ok(decide::digest_of(diff.as_deref().unwrap_or_default()))
}

/// Run `overbridge guard <argv>`; none for a word this crate does not serve.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let (word, rest) = argv.split_first()?;

    match word.as_str() {
        "ls" => Some(ls(env)),
        "show" => Some(show(env, rest.first().map(String::as_str))),
        "propose" => Some(write::propose(env, rest)),
        "draft" => Some(write::draft(env, rest)),
        "apply" | "reject" => Some(decide::decide(env, word.as_str(), rest)),
        "apply-shown" => Some(decide::decide_shown(env, "apply", rest)),
        "reject-shown" => Some(decide::decide_shown(env, "reject", rest)),
        _ => None,
    }
}
