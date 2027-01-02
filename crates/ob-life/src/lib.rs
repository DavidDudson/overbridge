//! The lifecycle commands as native clients, each owning stdout, stderr and exit code.
//!
//! `run` answers a command or returns `None` with nothing printed or changed. A failure is `overbridge:
//! <message>` on stderr, exit 1.

#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

use ob_prlist::Bots;
use ob_provider::Registry;
use ob_refresh::top_port::TopProviders;
use std::io::Write;

use ob_cli::Env;

mod add;
mod admin;
mod agent_exec;
mod args;
mod armada;
mod block;
mod branches;
mod branches_cmd;
mod branches_remote;
mod branches_remote_run;
mod branches_run;
mod caller;
mod capacity;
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
mod diff_patch;
mod failure;
mod gh_pr;
mod go;
mod gui;
mod heads;
mod hosted;
mod hosted_net;
mod icebox;
mod inbox_wake;
mod keep;
mod keep_fault;
mod layout;
mod light_read;
mod login_watch;
mod lsp_optin;
mod merge_cancel;
mod model;
mod names;
mod new;
mod next;
mod notes;
mod opening;
mod order;
mod overrides;
mod pr_labels;
mod pr_record;
mod progress_facts;
mod relaunch;
mod release;
mod restart;
mod resume;
mod review_approve;
mod review_dismiss;
mod rm;
mod rm_answers;
mod rm_apps;
mod rm_backup;
mod rm_begin;
mod rm_begin_cmd;
mod rm_cache;
mod rm_facts;
mod rm_finish;
mod rm_folder;
mod rm_orphan;
mod rm_outcome;
mod rm_recheck;
mod rm_run;
mod rm_sessions;
mod rm_stop;
mod rm_types;
mod rm_unsaved;
mod run_read;
mod schedule_tick;
mod send;
mod session_agent;
mod spawn_spec;
mod stack_submit;
mod start;
mod start_agent;
mod start_branch;
mod start_many;
mod state;
mod tab;
#[cfg(test)]
mod testkit_bots;
mod thaw;
mod top_sweep;
mod up;
mod wait;
mod wait_reads;
mod watch_blockers;
mod watch_cmd;
mod watch_deliver;
mod watch_fault;
mod watch_local_review;
mod watch_prs;
mod watch_review;
mod watch_session;
mod watch_unreadable;
mod watch_waits;
mod watch_wake;
mod window;

pub use cleanup_log::{CleanupRecord, Outcome, record_cleanup};
pub use hosted::{Reply, SessionApi, enabled};
pub use hosted_net::SocketApi;
pub use rm::{RemoveError, RemoveIo, remove_workspace};
pub use rm_apps::stop_apps;
pub use rm_begin::{Begin, BeginIo, SpawnError, begin_removal, worker_spawner};
pub use rm_recheck::{cleanup_refusal, workspace_cleanable};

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
    &["diff", "patch"],
    &["go"],
    &["tab"],
    &["thaw"],
    &["restart"],
    &["next"],
    &["icebox"],
    &["pause"],
    &["block"],
    &["wait"],
    &["armada"],
    &["relaunch"],
    &["agent-exec"],
    &["gui"],
    &["up"],
    &["admin"],
    &["model"],
    &["pr"],
    &["gh", "pr"],
    &["gh", "stack"],
    &["override"],
    &["review", "approve"],
    &["review", "dismiss"],
    &["top", "sweep"],
    &["agent-spawn-spec"],
    &["keep", "tick"],
    &["schedule", "tick"],
    &["watch", "effect"],
    &["watch", "wake"],
];

/// What a command runs against: the clock, the two streams.
pub struct Io<'io> {
    pub now_ms: u64,
    pub out: &'io mut dyn Write,
    pub err: &'io mut dyn Write,
    /// Reads an environment variable.
    pub var: &'io dyn Fn(&str) -> Option<String>,
    /// obd, which `rm` asks to end the PTY sessions of the removed workspace; none when the server is disabled.
    pub obd: Option<&'io SocketApi>,
    /// What was piped to the command, read when a command asks.
    pub stdin: &'io dyn Fn() -> String,
    /// Run just before the GUI window opens: `ob` starts or replaces obd here, and its error keeps the window shut.
    pub before_window: &'io dyn Fn() -> Result<(), String>,
    pub providers: Registry,
    /// The linked trackers' status reads.
    pub trackers: &'io [ob_tickets::StatusProvider],
    /// The linked trackers' item reads and writes.
    pub items: ob_work::ItemProviders,
    /// The linked trackers' top item reads.
    pub tops: TopProviders,
    pub bots: Bots,
}

impl std::fmt::Debug for Io<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Io")
            .field("now_ms", &self.now_ms)
            .finish_non_exhaustive()
    }
}

/// What every command needs besides its arguments: where it runs, when, where it prints.
pub(crate) struct Ctx<'ctx> {
    pub(crate) bots: Bots,
    pub(crate) env: &'ctx Env,
    pub(crate) now_ms: u64,
    pub(crate) out: &'ctx mut dyn Write,
    pub(crate) err: &'ctx mut dyn Write,
    pub(crate) var: &'ctx dyn Fn(&str) -> Option<String>,
    pub(crate) obd: Option<&'ctx SocketApi>,
    pub(crate) stdin: &'ctx dyn Fn() -> String,
    pub(crate) before_window: &'ctx dyn Fn() -> Result<(), String>,
    pub(crate) trackers: &'ctx [ob_tickets::StatusProvider],
    pub(crate) items: ob_work::ItemProviders,
    pub(crate) tops: TopProviders,
    pub(crate) providers: Registry,
}

impl Ctx<'_> {
    /// What an agent's launch reads and says, over this context.
    pub(crate) fn site(&mut self) -> ob_launch::Site<'_> {
        ob_launch::Site {
            providers: self.providers,
            env: self.env,
            var: self.var,
            err: &mut *self.err,
        }
    }
}

/// Whether the next major's behaviour is on.
pub(crate) fn next_major(ctx: &Ctx<'_>) -> bool {
    ob_proc::next_major() || (ctx.var)("OVERBRIDGE_NEXT").as_deref() == Some("1")
}

/// Where lifecycle passes say what they did.
pub(crate) fn journal(ctx: &Ctx<'_>) -> ob_automation::Log {
    ob_automation::root_log(&ctx.env.root, &ctx.env.meta())
}

/// The context a command runs in over `env` and `io`.
pub(crate) fn ctx_of<'ctx>(env: &'ctx Env, io: &'ctx mut Io<'_>) -> Ctx<'ctx> {
    Ctx {
        bots: io.bots,
        env,
        now_ms: io.now_ms,
        out: &mut *io.out,
        err: &mut *io.err,
        var: io.var,
        obd: io.obd,
        stdin: io.stdin,
        before_window: io.before_window,
        providers: io.providers,
        trackers: io.trackers,
        items: io.items,
        tops: io.tops,
    }
}

/// Add a ticket just filed from the folder `dir` to the armada its filer works for: what to tell the
/// filer, none when there is no such armada.
pub fn follow_up(env: &Env, filed: &ob_work::Filed<'_>, io: &mut Io<'_>) -> Option<String> {
    armada::follow::join(&ctx_of(env, io), filed)
}

/// Run `args` (the words from the command name on): the exit code, or `None` when this crate cannot answer them.
pub fn run(env: &Env, args: &[String], io: &mut Io<'_>) -> Option<i32> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();

    if let ["review", "dismiss", rest @ ..] = words.as_slice() {
        return Some(review_dismiss::run(env, rest, io));
    }
    if let ["override", rest @ ..] = words.as_slice() {
        return Some(overrides::run(env, rest, io));
    }
    if let ["review", "approve", rest @ ..] = words.as_slice() {
        return Some(review_approve::run(env, rest, io));
    }
    let mut ctx = ctx_of(env, io);

    if let ["gh", "pr", rest @ ..] = words.as_slice() {
        let done = gh_pr::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["gh", "stack", rest @ ..] = words.as_slice() {
        let done = stack_submit::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["top", "sweep", rest @ ..] = words.as_slice() {
        let done = top_sweep::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["keep", rest @ ..] = words.as_slice() {
        let done = keep::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["schedule", rest @ ..] = words.as_slice() {
        let done = schedule_tick::run(&ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["agent-exec", rest @ ..] = words.as_slice() {
        let done = agent_exec::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["rm", rest @ ..] = words.as_slice()
        && rest.contains(&"--begin")
    {
        let done = rm_begin_cmd::run(&ctx, rest).map(|()| 0);

        return finish(&mut ctx, done);
    }
    if let ["watch", rest @ ..] = words.as_slice() {
        let done = match rest {
            ["wake", ..] => watch_wake::run(&mut ctx, rest),
            _ => watch_cmd::run(&mut ctx, rest),
        }
        .map(|()| 0);

        return finish(&mut ctx, done);
    }
    if let ["up", rest @ ..] = words.as_slice() {
        let done = up::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    if let ["gui", rest @ ..] = words.as_slice() {
        let done = gui::run(&mut ctx, rest);

        return finish(&mut ctx, done);
    }
    let done = match words.as_slice() {
        ["add", rest @ ..] => add::run(&mut ctx, rest),
        ["new", rest @ ..] => new::run(&mut ctx, rest),
        ["admin", rest @ ..] => admin::run(&mut ctx, rest),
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
        ["diff", "patch", rest @ ..] => diff_patch::run(&mut ctx, rest),
        ["go", rest @ ..] => go::run(&mut ctx, rest),
        ["tab", rest @ ..] => tab::run(&mut ctx, rest),
        ["thaw", rest @ ..] => thaw::run(&mut ctx, rest),
        ["restart", rest @ ..] => restart::run(&mut ctx, rest),
        ["next", ..] => next::run(&mut ctx),
        ["icebox", rest @ ..] => icebox::run(&mut ctx, rest),
        ["pause", rest @ ..] => icebox::pause(&mut ctx, rest),
        ["armada", rest @ ..] => armada::run(&mut ctx, rest),
        ["block", rest @ ..] => block::run(&mut ctx, rest),
        ["wait", rest @ ..] => wait::run(&mut ctx, rest),
        ["relaunch", rest @ ..] => relaunch::run(&mut ctx, rest),
        ["model", rest @ ..] => model::run(&mut ctx, rest),
        ["pr", rest @ ..] => pr_record::run(&mut ctx, rest),
        ["agent-spawn-spec", rest @ ..] => spawn_spec::run(&mut ctx, rest),
        _ => Err(Failure::Fallback),
    };

    finish(&mut ctx, done.map(|()| 0))
}

/// The exit code a command ended with, or none for [`Failure::Fallback`]; a failure is said on stderr and ends with 1.
fn finish(ctx: &mut Ctx<'_>, done: Result<i32, Failure>) -> Option<i32> {
    match done {
        Ok(code) => Some(code),
        Err(Failure::Fallback) => None,
        Err(Failure::Reported) => Some(1),
        Err(Failure::Message(text)) => {
            drop(writeln!(ctx.err, "overbridge: {text}"));
            Some(1)
        }
    }
}
