use std::path::Path;

pub(crate) const USAGE: &str = "usage: overbridge request --why <text> [--reaches <text>] [--undo <text>] [--cwd <dir>] [--timeout <s>] [--wait <s> | --no-wait] -- <program> [args...]\n       overbridge request status|wait <id> [--wait <s>]";

pub(crate) const USER_USAGE: &str = "user commands: overbridge request ls [--all] | show <id> | approve <id> [--workspace] | deny <id> | grants | revoke <workspace>";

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

pub(crate) struct Facts<'a> {
    pub(crate) meta: &'a Path,
    /// The workspace this process is bound to, if any.
    pub(crate) ws: Option<&'a str>,
    pub(crate) now: &'a dyn Fn() -> i64,
    /// Waits this many milliseconds.
    pub(crate) sleep: &'a dyn Fn(i64),
    /// `request.enabled`.
    pub(crate) enabled: bool,
    /// An agent runs this process (`CLAUDECODE` or a `claude` ancestor); user commands refuse then.
    pub(crate) under_agent: bool,
    /// Like an agent, an admin workspace never decides requests.
    pub(crate) admin: bool,
    /// Asks at the terminal; true on `y`. None when no one is at a terminal, and then no request can be decided.
    pub(crate) confirm: Option<&'a dyn Fn(&str) -> bool>,
    pub(crate) runner: &'a crate::run::RunCtx<'a>,
}
