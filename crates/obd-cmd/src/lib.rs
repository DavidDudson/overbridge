//! The commands the daemon owns, run as clients with their own stdio and exit code: each is a thin front over a pass or a
//! read that `obd` runs.

use ob_cli::Env;
use ob_provider::Registry;
pub use ob_work::{Exit, Io};
use std::collections::BTreeMap;
use std::sync::Arc;

use ob_machine::tops::TopData;

mod jsnum;
mod priority;
mod reap;
mod reclaim;
mod scan;
mod usage;
mod watch;

pub type Stored<'run> = &'run dyn Fn() -> Option<ob_proc::usage::Snapshot>;

pub type Machine<'run> = &'run dyn Fn() -> Option<serde_json::Value>;

pub type Views<'run> = (Machine<'run>, Machine<'run>);

fn held_tops(tops: Machine<'_>) -> impl TopData {
    match tops() {
        Some(serde_json::Value::Object(all)) => all
            .into_iter()
            .map(|(ws, cache)| (ws, Arc::new(cache)))
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[
    &["priority"],
    &["reclaim"],
    &["reap"],
    &["usage"],
    &["watch", "ls"],
    &["watch", "rm"],
    &["watch", "toggle"],
];

/// Run `args` (the words from the command name on).
pub fn run(
    env: &Env,
    args: &[String],
    io: &mut Io<'_>,
    stored: Stored<'_>,
    ((machine, tops), providers): (Views<'_>, Registry),
) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["priority", rest @ ..] => priority::run(env, rest, io, (machine, tops)),
        ["reclaim", rest @ ..] => reclaim::run(env, rest, io, stored, (machine, tops, providers)),
        ["reap", rest @ ..] => reap::run(env, rest, io),
        ["usage", rest @ ..] => usage::run(env, rest, io, stored),
        ["watch", rest @ ..] => watch::run(env, rest, io, machine),
        _ => Exit::Fallback,
    }
}
