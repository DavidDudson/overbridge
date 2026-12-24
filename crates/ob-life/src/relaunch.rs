//! `overbridge relaunch <name>` and the restart `overbridge model` asks for (`relaunch` and `switchModel` in `src/relaunch.ts`).
//!
//! Writes a handoff, stores the new launch settings and restarts the agent on `/read-handoff`: by asking its supervisor (a request
//! file and `SIGUSR2`), else by reopening the tab.

use crate::add::scaffold;
use ob_fs::inbox::{claim_waiter, stranded, waiter_path};
use ob_ws::LaunchRole;
use rustix::process::{Pid, Signal, kill_process};
use serde_json::{Map, Value};

use ob_proto::state::AgentLaunch;
use ob_pty::supervise::{
    Launcher, RelaunchRequest, SessionMode, now_ms, read_launcher, relaunch_request_path,
    write_relaunch_request,
};
use ob_ws::{
    Handoff, LaunchFlags, Reason, agent_state, at_rest, is_empty_launch, launch_from_flags,
    only_model_changed, only_shorthands, thaw_first_message, turn_over, uses_claude_only,
    write as write_handoff,
};

use crate::Ctx;
use crate::args::parse;
use crate::caller::{Caller, current_caller};
use crate::failure::Failure;
use crate::icebox::rows;
use crate::layout::{ORCHESTRATION, tab_spec};
use crate::opening::{Opening, log, require_tab, verify_agent};
use crate::order::{is_removing, pid_alive};
use crate::state::{agent_of, read_workspace, repo_names, require_ws, with_state, workspace};
use crate::watch_deliver::has_agent_pane;
use ob_mux::TabFocus;

const USAGE: &str = "usage: overbridge relaunch <name> [--no-code-mode] [--chrome] [--env NAME=VALUE]... [--prompt text] [--fresh] [--force] [--keep-launch] [-- agent args]";

type Record = Map<String, Value>;

/// What a relaunch changes, which decides what an agent may pass.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Change {
    Settings,
    Model,
    Keep,
}

/// What to relaunch with.
pub(crate) struct Options<'how> {
    pub(crate) launch: AgentLaunch,
    pub(crate) change: Change,
    pub(crate) next: Option<&'how str>,
    pub(crate) prompt: Option<&'how str>,
    pub(crate) session: SessionMode,
    pub(crate) force: bool,
    /// Apply from the next turn: never stop a turn in progress and send no message.
    pub(crate) when_idle: bool,
}

/// What [`apply_when_idle`] did with the change.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Applied {
    /// No agent is running; its next start takes the change.
    Stored,
    /// The agent is restarting now.
    Restarting,
    /// The host restarts it when the turn in progress is over.
    Waiting,
}

/// Whether obd hosts the agent: it records the agent itself as its launcher.
const fn hosted(launcher: Launcher) -> bool {
    launcher.pid == launcher.child
}

pub(crate) use ob_launch::current_launch;

/// Whether the live launcher of `ws` is up: its supervisor and its agent both run.
fn live_launcher(ctx: &Ctx<'_>, ws: &str) -> Option<Launcher> {
    read_launcher(&ctx.env.meta(), ws)
        .filter(|launcher| pid_alive(launcher.pid.into()) && pid_alive(launcher.child.into()))
}

/// Whether `ws` has an agent that could still take an event: a live launcher, or an agent pane in its tab.
pub(crate) fn agent_running(ctx: &Ctx<'_>, ws: &str) -> bool {
    live_launcher(ctx, ws).is_some() || has_agent_pane(ctx, ws)
}

/// Refuse a relaunch that must not happen, before anything is written. Returns the caller runs in `ws`'s own tab and its supervisor.
fn assert_relaunchable(
    ctx: &Ctx<'_>,
    ws: &str,
    record: &Record,
    opts: &Options<'_>,
    caller: &Caller,
) -> Result<(bool, Option<Launcher>), Failure> {
    if ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws) {
        return Err(Failure::say(format!(
            "{ws} is an orchestration tab. It restarts its own Claude when Claude exits"
        )));
    }
    if is_removing(record, ctx.now_ms) {
        return Err(Failure::say(format!("{ws} is being removed")));
    }
    if !opts.when_idle && record.get("iceboxed").is_some_and(|mark| !mark.is_null()) {
        return Err(Failure::say(format!(
            "{ws} is iceboxed. `overbridge thaw {ws}` starts its agent"
        )));
    }
    let agent = agent_of(record)?;

    if agent != "claude" && uses_claude_only(&opts.launch) {
        return Err(Failure::say(format!(
            "{ws} runs {agent}. --no-code-mode and --chrome are Claude Code settings"
        )));
    }

    if let Some(other) = caller.ws.as_deref().filter(|other| *other != ws)
        && caller.agent
    {
        return Err(Failure::say(format!(
            "an agent can relaunch only its own workspace ({other}), not {ws}"
        )));
    }
    let agent_may = match opts.change {
        Change::Model => only_model_changed(&opts.launch, &current_launch(record)?),
        Change::Settings => only_shorthands(&opts.launch),
        Change::Keep => true,
    };

    if !agent_may && (caller.agent || !caller.interactive) {
        return Err(Failure::say(
            "--env and agent arguments are for the user. Run overbridge relaunch yourself, in a terminal. An agent can set only --no-code-mode, --chrome and the model (overbridge model)",
        ));
    }
    let in_own_tab = caller.ws.as_deref() == Some(ws);
    let launcher = live_launcher(ctx, ws);

    if !opts.when_idle && in_own_tab && launcher.is_none() {
        return Err(Failure::say(format!(
            "{ws}'s agent has no supervisor (an older overbridge started it), so a relaunch would close the tab it runs in. Run `overbridge relaunch {ws}` from another tab"
        )));
    }
    let meta = ctx.env.meta();
    let now = std::time::Duration::from_millis(ctx.now_ms).as_secs_f64() * 1000.0;

    if opts.when_idle {
        let cannot_wait = launcher.is_some_and(|found| !hosted(found));

        if cannot_wait && !turn_over(&meta, ws, now, &|pid| pid_alive(pid.into())) {
            return Err(Failure::say(format!(
                "{ws}'s agent is in a turn and its supervisor cannot wait for it. Rerun when the turn ends"
            )));
        }

        return Ok((in_own_tab, launcher));
    }
    let state = agent_state(&meta, ws, now, &|pid| pid_alive(pid.into()));
    let may_stop = opts.force || (in_own_tab && caller.agent);

    if !(may_stop || at_rest(state.as_deref())) {
        return Err(Failure::say(format!(
            "{ws}'s agent is {}. Wait for it to finish, or pass --force to stop it now",
            state.unwrap_or_default()
        )));
    }

    Ok((in_own_tab, launcher))
}

/// Ask the supervisor to restart the agent; false when it is gone, so the caller reopens the tab.
fn signal_supervisor(
    ctx: &mut Ctx<'_>,
    ws: &str,
    launcher: Launcher,
    prompt: &str,
    session: SessionMode,
) -> bool {
    let meta = ctx.env.meta();
    let request = RelaunchRequest {
        session,
        prompt: prompt.to_owned(),
        requested_at_ms: now_ms(),
        when_idle: false,
    };

    if write_relaunch_request(&meta, ws, &request).is_err() {
        return false;
    }
    let sent = i32::try_from(launcher.pid)
        .ok()
        .and_then(Pid::from_raw)
        .map_or(Err(rustix::io::Errno::SRCH), |pid| {
            kill_process(pid, Signal::USR2)
        });

    match sent {
        Ok(()) => true,
        Err(failed) => {
            drop(std::fs::remove_file(relaunch_request_path(&meta, ws)));
            let said = if failed == rustix::io::Errno::SRCH {
                "kill ESRCH".to_owned()
            } else {
                failed.to_string()
            };

            log(
                ctx,
                &format!(
                    "{ws}'s supervisor (pid {}) did not take the relaunch: {said}. Reopening the tab",
                    launcher.pid
                ),
            );

            false
        }
    }
}

/// What the restart sends the resumed session.
const REWAKE_PROMPT: &str = "overbridge restarted this session so inbox notices can wake it. Act on any notices above, else continue";

/// What stands between a stranded session and its restart.
struct Seen {
    focused: bool,
    resting: bool,
    held: bool,
}

/// Whether a stranded session may be restarted: nobody is looking at it and it is not working.
const fn may_restart(seen: &Seen) -> bool {
    !seen.focused && seen.resting && !seen.held
}

/// Restart an idle Claude that nothing can wake, once, with fresh settings. Returns whether it was asked to restart.
pub(crate) fn restart_stranded(ctx: &mut Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    let meta = ctx.env.meta();

    if !stranded(&meta, ws, ctx.now_ms) {
        return Ok(false);
    }
    let record = read_workspace(ctx, ws)?;
    let held = ORCHESTRATION.iter().any(|(tab, _pane)| *tab == ws)
        || is_removing(&record, ctx.now_ms)
        || record.get("iceboxed").is_some_and(|mark| !mark.is_null())
        || agent_of(&record)? != "claude";
    let focused = ctx.mux.in_session() && ctx.mux.current_tab().as_deref() == Some(ws);
    let state = agent_state(
        &meta,
        ws,
        std::time::Duration::from_millis(ctx.now_ms).as_secs_f64() * 1000.0,
        &|pid| pid_alive(pid.into()),
    );
    let Some(supervisor) = live_launcher(ctx, ws) else {
        return Ok(false);
    };

    let seen = Seen {
        focused,
        // a missing or expired state may be a long call, so only a recorded rest counts
        resting: state.is_some() && at_rest(state.as_deref()),
        held,
    };

    if !may_restart(&seen) {
        return Ok(false);
    }
    claim_waiter(&meta, ws).map_err(|failed| Failure::say(failed.to_string()))?;
    log(ctx, &format!("restarting {ws} so its inbox can wake it"));
    let sent = scaffold(ctx, ws)
        .map(|()| signal_supervisor(ctx, ws, supervisor, REWAKE_PROMPT, SessionMode::Continue));

    // a restart that did not happen is tried again on a later tick
    if !matches!(sent, Ok(true)) {
        drop(std::fs::remove_file(waiter_path(&meta, ws)));
    }

    sent
}

fn store_launch(ctx: &mut Ctx<'_>, ws: &str, stored: Option<Value>) -> Result<(), Failure> {
    with_state(ctx, |_ctx, state| {
        let current = workspace(state, ws)?;

        current.shift_remove("launch");

        if let Some(launch) = stored {
            current.insert("launch".to_owned(), launch);
        }

        Ok(())
    })
}

/// Store `opts.launch` and restart `ws`'s agent on its conversation from its next turn, with no handoff and no message.
pub(crate) fn apply_when_idle(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Record,
    opts: &Options<'_>,
) -> Result<Applied, Failure> {
    let caller = current_caller(ctx)?;
    let (_in_own_tab, launcher) = assert_relaunchable(ctx, ws, record, opts, &caller)?;
    let stored = (!is_empty_launch(&opts.launch))
        .then(|| serde_json::to_value(&opts.launch))
        .transpose()
        .map_err(|odd| Failure::say(odd.to_string()))?;

    store_launch(ctx, ws, stored)?;

    let Some(supervisor) = launcher else {
        return Ok(Applied::Stored);
    };

    if !hosted(supervisor) {
        let sent = signal_supervisor(ctx, ws, supervisor, "", opts.session);

        return Ok(if sent {
            Applied::Restarting
        } else {
            Applied::Stored
        });
    }
    let meta = ctx.env.meta();
    let request = RelaunchRequest {
        session: opts.session,
        prompt: String::new(),
        requested_at_ms: now_ms(),
        when_idle: true,
    };

    write_relaunch_request(&meta, ws, &request).map_err(|fault| Failure::say(fault.to_string()))?;
    let now = std::time::Duration::from_millis(ctx.now_ms).as_secs_f64() * 1000.0;

    Ok(if turn_over(&meta, ws, now, &|pid| pid_alive(pid.into())) {
        Applied::Restarting
    } else {
        Applied::Waiting
    })
}

/// Write a handoff, store `opts.launch`, and restart `ws`'s agent on `/read-handoff`; returns the handoff path.
pub(crate) fn relaunch(
    ctx: &mut Ctx<'_>,
    ws: &str,
    record: &Record,
    opts: &Options<'_>,
) -> Result<String, Failure> {
    let caller = current_caller(ctx)?;
    let (in_own_tab, launcher) = assert_relaunchable(ctx, ws, record, opts, &caller)?;
    let repos = repo_names(record)?;
    let rows = rows(ctx, ws, record, &repos);
    let default_next =
        format!("`overbridge relaunch {ws}` restarted the agent. Continue the task in progress");
    let handoff = write_handoff(
        &ctx.env.root,
        &Handoff {
            ws,
            reason: Reason::Relaunch,
            next: opts.next.unwrap_or(&default_next),
            rows: &rows,
        },
        ctx.now_ms,
    )
    .map_err(|failed| Failure::say(failed.to_string()))?
    .display()
    .to_string();
    // a repos.toml or agent fault that would fail the tab must fail before the launch settings are stored
    let prompt = thaw_first_message(opts.prompt);
    let dir = tab_spec_cwd(ctx, ws, record, &prompt)?;
    let stored = if is_empty_launch(&opts.launch) {
        None
    } else {
        Some(serde_json::to_value(&opts.launch).map_err(|odd| Failure::say(odd.to_string()))?)
    };

    store_launch(ctx, ws, stored)?;

    if let Some(supervisor) = launcher
        && signal_supervisor(ctx, ws, supervisor, &prompt, opts.session)
    {
        // from the agent's own tab the restart stops this very process, so there is nothing left to wait with
        if !in_own_tab {
            verify_agent(ctx, ws, &dir, Some(&prompt))?;
        }

        return Ok(handoff);
    }

    if in_own_tab {
        return Err(Failure::say(format!(
            "{ws}'s supervisor is gone, and reopening the tab would close the one this runs in. Run `overbridge relaunch {ws}` from another tab"
        )));
    }

    if ctx.mux.in_session() && ctx.mux.tabs().contains(&ws.to_owned()) {
        let _closed = ctx.mux.close_tab(ws);
    }
    let fresh = read_workspace(ctx, ws)?;
    let opening = Opening {
        ws,
        record: &fresh,
        prompt: Some(&prompt),
        resume: opts.session == SessionMode::Continue,
        focus: TabFocus::Foreground,
        role: LaunchRole::Implementer,
    };

    require_tab(ctx, &opening)?;
    let dir = tab_spec_cwd_of(ctx, ws, &fresh, &prompt, opts.session)?;

    verify_agent(ctx, ws, &dir, Some(&prompt))?;

    Ok(handoff)
}

fn tab_spec_cwd(ctx: &Ctx<'_>, ws: &str, record: &Record, prompt: &str) -> Result<String, Failure> {
    Ok(tab_spec(
        ctx,
        ws,
        record,
        (LaunchRole::Implementer, Some(prompt)),
        true,
    )?
    .main
    .cwd)
}

fn tab_spec_cwd_of(
    ctx: &Ctx<'_>,
    ws: &str,
    record: &Record,
    prompt: &str,
    session: SessionMode,
) -> Result<String, Failure> {
    Ok(tab_spec(
        ctx,
        ws,
        record,
        (LaunchRole::Implementer, Some(prompt)),
        session == SessionMode::Continue,
    )?
    .main
    .cwd)
}

/// `overbridge relaunch`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<(), Failure> {
    let parsed = parse(
        words,
        &["prompt", "env"],
        &["no-code-mode", "chrome", "fresh", "force", "keep-launch"],
    )?;
    // everything after the `--` terminator goes to the agent and is a positional too; a `--` given as an option's value was refused
    // as ambiguous by the parse, so the first one left is the terminator
    let agent_args: Vec<&str> = words
        .iter()
        .position(|word| *word == "--")
        .map_or_default(|at| words.iter().skip(at.saturating_add(1)).copied().collect());
    let names = parsed.positionals.len().saturating_sub(agent_args.len());
    let [asked] = parsed.positionals.get(..names).unwrap_or_default() else {
        return Err(Failure::say(USAGE));
    };
    let launch = launch_from_flags(&LaunchFlags {
        no_code_mode: parsed.flag("no-code-mode"),
        chrome: parsed.flag("chrome"),
        env: parsed.all("env").to_vec(),
        args: agent_args.iter().map(|word| (*word).to_owned()).collect(),
    })
    .map_err(|fault| Failure::say(fault.to_string()))?;
    let ws = require_ws(ctx, Some(asked))?;
    let record = read_workspace(ctx, &ws)?;
    let (launch, change) = if !parsed.flag("keep-launch") {
        (launch, Change::Settings)
    } else if is_empty_launch(&launch) {
        (current_launch(&record)?, Change::Keep)
    } else {
        return Err(Failure::say("--keep-launch takes no launch settings"));
    };
    let handoff = relaunch(
        ctx,
        &ws,
        &record,
        &Options {
            launch,
            change,
            next: None,
            prompt: parsed.value("prompt"),
            session: if parsed.flag("fresh") {
                SessionMode::Fresh
            } else {
                SessionMode::Continue
            },
            force: parsed.flag("force"),
            when_idle: false,
        },
    )?;

    drop(writeln!(
        ctx.out,
        "relaunching {ws}. The handoff is at {handoff}"
    ));

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Seen, may_restart};

    #[test]
    fn only_an_unwatched_idle_workspace_is_restarted() {
        let cases = [
            ((false, true, false), true),
            ((true, true, false), false),
            ((false, false, false), false),
            ((false, true, true), false),
        ];

        for ((focused, resting, held), expected) in cases {
            let seen = Seen {
                focused,
                resting,
                held,
            };

            assert_eq!(may_restart(&seen), expected);
        }
    }
}
