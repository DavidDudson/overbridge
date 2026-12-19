//! What a command prints and the facts it reads besides the store.

use std::path::Path;

pub(crate) const USAGE: &str = "usage: overbridge request --why <text> [--cwd <dir>] [--timeout <s>] [--wait <s> | --no-wait] -- <program> [args...]\n       overbridge request status|wait <id> [--wait <s>]";

pub(crate) const USER_USAGE: &str = "user commands: overbridge request ls [--all] | show <id> | approve <id> [--workspace] | deny <id> | grants | revoke <workspace>";

/// What a command prints and the code it exits with.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) code: i32,
    pub(crate) text: String,
}

pub(crate) fn reply(code: i32, lines: &[&str]) -> Reply {
    Reply {
        code,
        text: lines.join("\n"),
    }
}

pub(crate) fn reply_owned(code: i32, lines: &[String]) -> Reply {
    Reply {
        code,
        text: lines.join("\n"),
    }
}

/// The facts a command reads, apart from the store.
pub(crate) struct Facts<'a> {
    pub(crate) meta: &'a Path,
    /// The workspace this process is bound to, if any.
    pub(crate) ws: Option<&'a str>,
    pub(crate) now: &'a dyn Fn() -> i64,
    /// Waits for this many milliseconds.
    pub(crate) sleep: &'a dyn Fn(i64),
    /// `request.enabled`.
    pub(crate) enabled: bool,
    /// An agent runs this process (`CLAUDECODE`, or a `claude` ancestor). User commands refuse then.
    pub(crate) under_agent: bool,
    /// The bound workspace is an admin workspace: like an agent, it never decides requests.
    pub(crate) admin: bool,
    /// Shows a question to the person at the terminal and says whether they answered `y`; None when no one is at a terminal, and then no
    /// request can be decided.
    pub(crate) confirm: Option<&'a dyn Fn(&str) -> bool>,
    /// What running a request reads and spawns.
    pub(crate) runner: &'a crate::run::RunCtx<'a>,
    /// Hands a decision the user confirmed (verdict, whole id, digest) to the daemon; None when the daemon cannot take it and the pane
    /// decides itself.
    pub(crate) remote: Option<Remote<'a>>,
}

/// How the daemon ended a decision: whether it worked and what it printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaemonDecision {
    /// The command exited 0.
    pub ok: bool,
    /// What it printed, or why it failed.
    pub text: String,
}

/// Asks the daemon to decide a request: verdict (`approve`, `workspace` or `deny`), whole id, digest.
pub type Remote<'a> = &'a dyn Fn(&str, &str, &str) -> Option<DaemonDecision>;
