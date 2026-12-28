//! Opening a workspace's tab and checking its agent came up, which `tab` and `thaw` share.

use ob_ws::LaunchRole;
use std::cell::RefCell;
use std::time::Duration;

use ob_fs::{Pace as _, SystemPace};
use ob_mux::{MuxResult, TabFocus};
use ob_pty::supervise::{now_ms, read_launcher};
use ob_shellview::shell_quote;
use ob_ws::{Conversation, Recovery, Reopen, Watch, ensure_agent_pane, require_agent};

use crate::Ctx;
use crate::failure::Failure;
use crate::layout::{own_command, tab_spec};
use crate::order::pid_alive;
use crate::session_agent::{self, Ensured};
use crate::up::headless;

/// How long to wait before each retry of a tab tmux refused to open.
const RETRY_DELAYS_MS: [u64; 2] = [250, 500];
/// Set (the test runner does) to skip the wait for a real agent, which a fake multiplexer never starts.
const SKIP_VERIFY_ENV: &str = "OVERBRIDGE_NO_AGENT_CHECK";
/// How many times to open an agent pane that never came up again.
const REOPEN_RETRIES: u32 = 2;

pub(crate) fn log(ctx: &mut Ctx<'_>, text: &str) {
    drop(writeln!(ctx.err, "{text}"));
}

/// The command that opens `ws`'s tab later, from inside the session.
pub(crate) fn tab_command(ws: &str, prompt: Option<&str>) -> String {
    let mut command = format!("overbridge tab {}", shell_quote(ws));

    if let Some(text) = prompt.filter(|text| !text.is_empty()) {
        command.push_str(" --prompt ");
        command.push_str(&shell_quote(text));
    }

    command
}

/// The tab to open: the workspace, its record, the agent's first message, whether it continues its conversation, and the focus.
#[derive(Clone, Copy)]
pub(crate) struct Opening<'open> {
    pub(crate) ws: &'open str,
    pub(crate) record: &'open serde_json::Map<String, serde_json::Value>,
    pub(crate) prompt: Option<&'open str>,
    pub(crate) resume: bool,
    pub(crate) focus: TabFocus,
    /// The role the agent starts with.
    pub(crate) role: LaunchRole,
}

/// Open `ws` as a new tab of the running session, its agent starting on `prompt`.
pub(crate) fn open_tab(ctx: &mut Ctx<'_>, opening: &Opening<'_>) -> Result<MuxResult, Failure> {
    let Opening {
        ws,
        record,
        prompt,
        resume,
        focus,
        role,
    } = *opening;

    if !ctx.mux.in_session() {
        return Ok(without_tmux(ctx, opening));
    }
    let spec = tab_spec(ctx, ws, record, (role, prompt), resume)?;
    let mut result = ctx.tabs.open_tab(&spec, focus);

    for delay in RETRY_DELAYS_MS {
        if result.ok {
            break;
        }
        let why = result.error.as_deref().unwrap_or("no reason given");
        log(
            ctx,
            &format!("could not open a tab for {ws}: {why}. Retrying"),
        );
        SystemPace.pause(Duration::from_millis(delay));

        if ctx.mux.tabs().contains(&ws.to_owned()) {
            return Ok(MuxResult::OK);
        }
        result = ctx.tabs.open_tab(&spec, focus);
    }

    if !result.ok {
        let why = result.error.as_deref().unwrap_or("no reason given");
        log(ctx, &format!("could not open a tab for {ws}: {why}"));
    }

    Ok(result)
}

/// With no tmux there is no tab: obd runs the agent. Only an implementer can start there.
fn without_tmux(ctx: &mut Ctx<'_>, opening: &Opening<'_>) -> MuxResult {
    let Opening {
        ws,
        prompt,
        resume,
        role,
        ..
    } = *opening;
    let Some(api) = headless(ctx).filter(|_| role == LaunchRole::Implementer) else {
        log(
            ctx,
            &format!("{ws} has no tab outside tmux. Run `overbridge up` to open it"),
        );

        return MuxResult::OK;
    };
    let pause = |delay| SystemPace.pause(delay);

    match session_agent::ensure(api, &pause, ws, (prompt, resume)) {
        Ok(Ensured::Started) => log(ctx, &format!("{ws}: its agent runs on the server")),
        Ok(Ensured::Running) if prompt.is_some_and(|text| !text.is_empty()) => {
            log(
                ctx,
                &format!("{ws} already runs its agent. Prompt not sent"),
            );
        }
        Ok(Ensured::Running) => {}
        Err(why) => {
            return MuxResult {
                ok: false,
                error: Some(why),
            };
        }
    }

    MuxResult::OK
}

/// After a tab opened, make sure the agent really runs; open its pane again when it did not.
pub(crate) fn verify_agent(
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
            role: LaunchRole::Implementer,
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
pub(crate) fn sidebar_pane(ctx: &Ctx<'_>, ws: &str) -> Option<String> {
    sidebar_pane_in(&ctx.env.meta(), ws)
}

/// `sidebar_pane` for a caller with no `Ctx`: the pane recorded under the metadata folder `meta`.
pub(crate) fn sidebar_pane_in(meta: &std::path::Path, ws: &str) -> Option<String> {
    std::fs::read_to_string(meta.join("sidebars").join(ws))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|id| !id.is_empty())
}

/// `open_tab`, failing with the recovery command if no tab opens. `resume` continues the agent's
/// conversation.
pub(crate) fn require_tab(ctx: &mut Ctx<'_>, opening: &Opening<'_>) -> Result<(), Failure> {
    let (ws, prompt) = (opening.ws, opening.prompt);
    let opened = open_tab(ctx, opening)?;

    if opened.ok {
        return Ok(());
    }
    let why = opened.error.as_deref().unwrap_or("no reason given");

    Err(Failure::say(format!(
        "{ws} exists but its tab did not open ({why}). Open it with: {}",
        tab_command(ws, prompt)
    )))
}
