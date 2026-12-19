//! The workspace lifecycle commands as native clients: each owns its stdout, stderr and exit code.
//!
//! `run` answers a command or says it cannot (`None`), in which case the caller runs the TypeScript CLI with nothing
//! printed or changed. A failure TypeScript words is worded here the same way: `overbridge: <message>` on stderr, exit 1.

#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use std::io::Write;

use ob_cli::Env;
use ob_mux::{Mux, TabLayout};

mod add;
mod args;
mod block;
mod branches;
mod branches_cmd;
mod branches_run;
mod caller;
mod checkout;
mod checkout_pr;
mod cleanup;
mod cleanup_gather;
mod cleanup_log;
mod cleanup_mark;
mod cleanup_rounds;
mod cleanup_scan;
mod cleanup_tracker;
pub mod config;
mod failure;
mod go;
mod heads;
mod host;
mod icebox;
mod keys;
mod layout;
mod lsp_optin;
mod model;
mod new;
mod next;
mod opening;
mod order;
mod pr_record;
mod press;
mod progress_facts;
mod relaunch;
mod release;
mod rm;
mod rm_apps;
mod rm_begin;
mod rm_cache;
mod rm_finish;
mod rm_folder;
mod rm_orphan;
mod rm_recheck;
mod rm_run;
mod rm_stop;
mod rm_types;
mod rm_unsaved;
mod send;
mod start;
mod start_agent;
mod start_branch;
mod start_many;
mod state;
mod tab;
mod thaw;

pub use cleanup_log::{CleanupRecord, Outcome, record_cleanup};
pub use host::tmux;
pub use rm::{RemoveError, RemoveIo, remove_workspace};
pub use rm_apps::stop_apps;
pub use rm_begin::{Begin, BeginIo, Landing, SpawnError, begin_removal, leave_tab, worker_spawner};

use failure::Failure;

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[
    &["add"],
    &["new"],
    &["checkout"],
    &["start"],
    &["release"],
    &["rm"],
    &["branches", "prune"],
    &["cleanup"],
    &["send"],
    &["layout"],
    &["go"],
    &["tab"],
    &["thaw"],
    &["next"],
    &["icebox"],
    &["block"],
    &["relaunch"],
    &["model"],
    &["keys"],
    &["pr"],
    &["top", "press"],
];

/// A multiplexer that lists and drives tabs and opens a workspace's tab.
pub trait Session: Mux + TabLayout {}

impl<Client: Mux + TabLayout> Session for Client {}

/// What a command runs against: the clock, the two streams and the multiplexer.
pub struct Io<'io> {
    pub now_ms: u64,
    pub out: &'io mut dyn Write,
    pub err: &'io mut dyn Write,
    pub mux: &'io dyn Session,
    /// Reads an environment variable.
    pub var: &'io dyn Fn(&str) -> Option<String>,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Io")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// What every command needs besides its arguments: where it runs, when, where it prints and what it types into.
pub(crate) struct Ctx<'ctx> {
    pub(crate) env: &'ctx Env,
    pub(crate) now_ms: u64,
    pub(crate) out: &'ctx mut dyn Write,
    pub(crate) err: &'ctx mut dyn Write,
    pub(crate) mux: &'ctx dyn Mux,
    pub(crate) tabs: &'ctx dyn TabLayout,
    pub(crate) var: &'ctx dyn Fn(&str) -> Option<String>,
}

/// Run `args` (the words from the command name on): the exit code, or `None` to run the TypeScript CLI.
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut ctx = Ctx {
        env,
        now_ms: io.now_ms,
        out: &mut *io.out,
        err: &mut *io.err,
        mux: io.mux,
        tabs: io.mux,
        var: io.var,
    };
    let done = match words.as_slice() {
        ["add", rest @ ..] => add::run(&mut ctx, rest),
        ["new", rest @ ..] => new::run(&mut ctx, rest),
        ["checkout", rest @ ..] => checkout::run(&mut ctx, rest),
        ["start", rest @ ..] => start::run(&mut ctx, rest),
        ["release", rest @ ..] => release::run(&mut ctx, rest),
        ["rm", rest @ ..] => rm_run::run(&mut ctx, rest),
        ["branches", "prune", rest @ ..] => branches_cmd::run(&mut ctx, rest),
        ["lsp", rest @ ..] => lsp_optin::run(&mut ctx, rest),
        ["cleanup", "mark", rest @ ..] => cleanup_mark::mark(&mut ctx, rest),
        ["cleanup", "unmark", rest @ ..] => cleanup_mark::unmark(&mut ctx, rest),
        ["cleanup", rest @ ..] => cleanup::run(&mut ctx, rest),
        ["send", rest @ ..] => send::run(&mut ctx, rest),
        ["layout", ..] => layout::run(&mut ctx),
        ["go", rest @ ..] => go::run(&mut ctx, rest),
        ["tab", rest @ ..] => tab::run(&mut ctx, rest),
        ["thaw", rest @ ..] => thaw::run(&mut ctx, rest),
        ["next", ..] => next::run(&mut ctx),
        ["icebox", rest @ ..] => icebox::run(&mut ctx, rest),
        ["block", rest @ ..] => block::run(&mut ctx, rest),
        ["relaunch", rest @ ..] => relaunch::run(&mut ctx, rest),
        ["model", rest @ ..] => model::run(&mut ctx, rest),
        ["keys", ..] => keys::run(&mut ctx),
        ["pr", rest @ ..] => pr_record::run(&mut ctx, rest),
        ["top", "press", rest @ ..] => press::run(&ctx, rest),
        _ => Err(Failure::Fallback),
    };

    match done {
        Ok(()) => Some(0),
        Err(Failure::Fallback) => None,
        Err(Failure::Reported) => Some(1),
        Err(Failure::Message(text)) => {
            drop(writeln!(ctx.err, "overbridge: {text}"));
            Some(1)
        }
    }
}
