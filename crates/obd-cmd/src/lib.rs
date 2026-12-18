//! The commands the daemon owns, run as clients with their own stdio and exit code: each is a thin front over a pass or a
//! read that `obd` runs.

use ob_cli::Env;
pub use ob_work::{Exit, Io};

mod jsnum;
mod priority;
mod reap;
mod reclaim;
mod scan;
mod usage;
mod watch;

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
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Exit {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    match words.as_slice() {
        ["priority", rest @ ..] => priority::run(env, rest, io),
        ["reclaim", rest @ ..] => reclaim::run(env, rest, io),
        ["reap", rest @ ..] => reap::run(env, rest, io),
        ["usage", rest @ ..] => usage::run(env, rest, io),
        ["watch", rest @ ..] => watch::run(env, rest, io),
        _ => Exit::Fallback,
    }
}
