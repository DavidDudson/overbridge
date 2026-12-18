//! The workspace lifecycle commands as native clients: each owns its stdout, stderr and exit code.
//!
//! `run` answers a command or says it cannot (`None`), in which case the caller runs the TypeScript CLI with nothing
//! printed or changed. A failure TypeScript words is worded here the same way: `overbridge: <message>` on stderr, exit 1.

#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use std::io::Write;

use ob_cli::Env;

mod args;
mod cleanup_mark;
mod failure;
mod heads;
mod release;
mod state;

use failure::Failure;

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[&["release"], &["cleanup", "mark"], &["cleanup", "unmark"]];

/// What every command needs besides its arguments: where it runs, when, and where it logs.
pub(crate) struct Ctx<'ctx> {
    pub(crate) env: &'ctx Env,
    pub(crate) now_ms: u64,
    pub(crate) err: &'ctx mut dyn Write,
}

/// Run `args` (the words from the command name on): the exit code, or `None` to run the TypeScript CLI.
pub fn run(env: &Env, now_ms: u64, args: &[String], err: &mut dyn Write) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut ctx = Ctx { env, now_ms, err };
    let done = match words.as_slice() {
        ["release", rest @ ..] => release::run(&mut ctx, rest),
        ["cleanup", "mark", rest @ ..] => cleanup_mark::mark(&mut ctx, rest),
        ["cleanup", "unmark", rest @ ..] => cleanup_mark::unmark(&mut ctx, rest),
        _ => Err(Failure::Fallback),
    };

    match done {
        Ok(()) => Some(0),
        Err(Failure::Fallback) => None,
        Err(Failure::Message(text)) => {
            drop(writeln!(ctx.err, "overbridge: {text}"));
            Some(1)
        }
    }
}
