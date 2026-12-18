//! `overbridge tab <name> [--prompt text]`: bring a workspace's tab to the front, opening it when it has none (`showTab` in
//! `src/start.ts`, `openTab` and `requireTab` in `src/tab.ts`).
//!
//! An iceboxed workspace is thawed by TypeScript's `thaw`, so this hands it back.

use std::cell::RefCell;
use std::time::Duration;

use ob_fs::{Pace as _, SystemPace};
use ob_mux::{MuxResult, TabFocus};
use ob_pty::supervise::{now_ms, read_launcher};
use ob_shellview::shell_quote;
use ob_ws::{Conversation, Recovery, Reopen, Watch, ensure_agent_pane, require_agent};

use crate::Ctx;
use crate::args::parse;
use crate::failure::Failure;
use crate::layout::{own_command, tab_spec};
use crate::order::{is_removing, pid_alive};
use crate::state::{read_workspace, require_ws};

const USAGE: &str = "usage: overbridge tab <name> [--prompt text]";
/// How long to wait before each retry of a tab tmux refused to open.
const RETRY_DELAYS_MS: [u64; 2] = [250, 500];
/// Set (the test runner does) to skip the wait for a real agent, which a fake multiplexer never starts.
const SKIP_VERIFY_ENV: &str = "OVERBRIDGE_NO_AGENT_CHECK";
/// How many times to open an agent pane that never came up again.
const REOPEN_RETRIES: u32 = 2;

fn log(ctx: &mut Ctx<'_>, text: &str) {
    drop(writeln!(ctx.err, "{text}"));
}

/// The command that opens `ws`'s tab later, from inside the session.
fn tab_command(ws: &str, prompt: Option<&str>) -> String {
    let mut command = format!("overbridge tab {}", shell_quote(ws));

    if let Some(text) = prompt.filter(|text| !text.is_empty()) {
        command.push_str(" --prompt ");
        command.push_str(&shell_quote(text));
    }

    command
}

/// Open `ws` as a new tab of the running session, its agent starting on `prompt`.
fn open_tab(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &serde_json::Map<String, serde_json::Value>,
    prompt: Option<&str>,
) -> Result<MuxResult, Failure> {
    if !ctx.mux.in_session() {
        log(
            ctx,
            &format!("{ws} has no tab outside tmux; run `overbridge up` to open it"),
        );

        return Ok(MuxResult::OK);
    }
    let spec = tab_spec(ctx, ws, record, prompt)?;
    let mut result = ctx.tabs.open_tab(&spec, TabFocus::Foreground);

    for delay in RETRY_DELAYS_MS {
        if result.ok {
            break;
        }
        let why = result.error.as_deref().unwrap_or("no reason given");
        log(
            ctx,
            &format!("could not open a tab for {ws}: {why}; retrying"),
        );
        SystemPace.pause(Duration::from_millis(delay));

        if ctx.mux.tabs().contains(&ws.to_owned()) {
            return Ok(MuxResult::OK);
        }
        result = ctx.tabs.open_tab(&spec, TabFocus::Foreground);
    }

    if !result.ok {
        let why = result.error.as_deref().unwrap_or("no reason given");
        log(ctx, &format!("could not open a tab for {ws}: {why}"));
    }

    Ok(result)
}

/// After a tab opened, make sure the agent really runs; open its pane again when it did not.
fn verify_agent(
    ctx: &mut Ctx<'_>,
    ws: &str,
    cwd: &str,
    prompt: Option<&str>,
) -> Result<(), Failure> {
    if !ctx.mux.in_session() || (ctx.var)(SKIP_VERIFY_ENV).is_some_and(|set| !set.is_empty()) {
        return Ok(());
    }
    let meta = ctx.env.meta();
    let own = own_command(ctx);
    let mux = ctx.mux;
    let err = RefCell::new(&mut *ctx.err);
    let up = || {
        read_launcher(&meta, ws).is_some_and(|launcher| {
            pid_alive(launcher.pid.into()) && pid_alive(launcher.child.into())
        })
    };
    let sleep = |ms: u64| SystemPace.pause(Duration::from_millis(ms));
    let watch = Watch {
        up: &up,
        now: &now_ms,
        sleep: &sleep,
    };
    let reopen = |first: Option<&str>| {
        let again = Reopen {
            ws,
            cwd,
            own: &own,
            now_ms: now_ms(),
            prompt: first,
            conversation: Conversation::Fresh,
        };

        ensure_agent_pane(mux, &again, &mut None)
    };
    let say = |text: &str| drop(writeln!(err.borrow_mut(), "{text}"));
    let recovery = Recovery {
        reopen: &reopen,
        retries: REOPEN_RETRIES,
        log: &say,
    };

    require_agent(ws, &watch, &recovery, prompt)
        .map_err(|stopped| Failure::say(stopped.to_string()))
}

/// The sidebar pane of `ws`, which the switch focuses.
fn sidebar_pane(ctx: &Ctx<'_>, ws: &str) -> Option<String> {
    std::fs::read_to_string(ctx.env.meta().join("sidebars").join(ws))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|id| !id.is_empty())
}

/// `overbridge tab`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(words, &["prompt"], &[])?;
    let [asked] = parsed.positionals.as_slice() else {
        return Err(Failure::say(USAGE));
    };
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;
    let prompt = parsed.value("prompt").filter(|text| !text.is_empty());

    if is_removing(&record, ctx.now_ms) {
        return Err(Failure::say(format!(
            "{ws} is being removed, so it gets no tab; once it is gone its claims are free"
        )));
    }
    if record.contains_key("iceboxed") {
        return Err(Failure::Fallback);
    }

    if ctx.mux.in_session() && ctx.mux.tabs().contains(&ws) {
        let pane = sidebar_pane(ctx, &ws);
        // switching to the tab that already has focus can fail, so the result is ignored
        drop(ctx.mux.go_to_tab(&ws, pane.as_deref()));

        if prompt.is_some() {
            log(ctx, &format!("{ws} already has a tab; prompt not sent"));
        }

        return Ok(());
    }

    let opened = open_tab(ctx, &ws, &record, prompt)?;

    if !opened.ok {
        let why = opened.error.as_deref().unwrap_or("no reason given");

        return Err(Failure::say(format!(
            "{ws} exists but its tab did not open ({why}). Open it with: {}",
            tab_command(&ws, prompt)
        )));
    }
    let cwd = tab_spec(ctx, &ws, &record, prompt)?.main.cwd;

    verify_agent(ctx, &ws, &cwd, prompt)
}
