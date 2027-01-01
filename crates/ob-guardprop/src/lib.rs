//! `overbridge guard` proposals under `<meta>/proposals`; `ls` and `show` are also the user's terminal commands, and the agent tools answer them in process.

mod args;
mod cache;
mod caller;
mod decide;
mod env;
mod failure;
mod open;
mod patch;
mod source;
mod store;
mod sweep;
mod view;
mod write;

use crate::env::find;
use crate::failure::Failure;
use crate::patch::try_patch;
use crate::store::{Proposal, list, read_config};
use crate::view::{describe, line};

pub use crate::cache::PatchCache;
pub use crate::caller::{Caller, caller};
pub use crate::env::{Env, Reply};
pub use crate::open::{Open, open};
pub use crate::store::random_id;
pub use crate::sweep::{Expired, expire};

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

/// An unreadable config is the error.
fn shown_diff(env: &Env<'_>, found: &Proposal) -> Result<Option<String>, Failure> {
    let Some(patch) = found.patch.as_deref() else {
        return Ok(None);
    };
    let current = read_config(env.config_file)?;

    Ok(Some(match try_patch(&current, patch, env.vocabulary) {
        Ok(applied) => applied.diff,
        Err(reason) => format!("(this patch no longer applies: {})", reason.text),
    }))
}

fn show(env: &Env<'_>, prefix: Option<&str>) -> Reply {
    let found = match find(env, prefix) {
        Ok(found) => found,
        Err(failure) => return Reply::said(1, &failure.text),
    };

    match shown_diff(env, &found) {
        Ok(shown) => {
            let mut rows = describe(&found, shown.as_deref(), env.now_ms);

            if found.status.is_open() {
                rows.extend(source::note(env.config_file, &found.id));
            }
            Reply::said(0, &rows.join("\n"))
        }
        Err(failure) => Reply::thrown(&failure.text),
    }
}

/// A frontend sends this diff digest with `apply-shown` or `reject-shown`.
///
/// # Errors
/// The proposal is unknown or the root config cannot be read.
pub fn shown_digest(env: &Env<'_>, prefix: &str) -> Result<String, String> {
    let found = find(env, Some(prefix)).map_err(|failure| failure.text)?;
    let diff = shown_diff(env, &found).map_err(|failure| failure.text)?;

    Ok(decide::digest_of(diff.as_deref().unwrap_or_default()))
}

/// `None` for a word this crate does not serve.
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
