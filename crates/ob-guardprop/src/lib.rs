//! `overbridge guard` proposals: the words this crate serves read the store under `<meta>/proposals`; `ls`, `show`, `apply` and `reject` are
//! the user's terminal commands, and the agent tools answer them in process.

mod args;
mod caller;
mod decide;
mod env;
mod failure;
mod patch;
mod shown;
mod store;
mod view;
mod write;

use crate::env::find;
use crate::shown::shown_diff;
use crate::store::list;
use crate::view::{describe, line};

pub use crate::caller::{Caller, caller, under_agent};
pub use crate::env::{Env, Reply};
pub use crate::store::random_id;

/// The words `ob` runs in Rust: the terminal forms of the served words.
pub const ROUTES: &[&[&str]] = &[
    &["guard", "ls"],
    &["guard", "show"],
    &["guard", "apply"],
    &["guard", "reject"],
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

/// Run `overbridge guard <argv>`; none for a word this crate does not serve.
#[must_use]
pub fn run(argv: &[String], env: &Env<'_>) -> Option<Reply> {
    let (word, rest) = argv.split_first()?;

    match word.as_str() {
        "ls" => Some(ls(env)),
        "show" => Some(show(env, rest.first().map(String::as_str))),
        "propose" => Some(write::propose(env, rest)),
        "draft" => Some(write::draft(env, rest)),
        "apply" | "reject" => Some(decide::decide(word, env, rest)),
        _ => None,
    }
}
