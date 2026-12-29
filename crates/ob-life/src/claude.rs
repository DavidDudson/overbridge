//! `overbridge claude <name> [--role check-wake] [-- claude args]`: the supervisor of an agent's pane.
//!
//! A workspace's agent runs under obd's session host when it takes it, else here: restarted when it exits on its own (resuming its
//! conversation, backing off on repeated quick exits) or on `overbridge relaunch`, and ended for good with the pane. The
//! orchestrator's tab runs a fresh session each time one ends, and shows the one obd already hosts for it instead.

use std::time::{Duration, Instant};

use ob_cli::Env;
use ob_pty::policy::{
    AfterExit, ExitFacts, RestartPlan, SPAWN_RETRY, STOP_SIGNALS, after_agent_exit, launch_args,
    restart_after,
};
use ob_pty::supervise::{ended_for_good, now_ms, relaunch_extra, take_relaunch_request};
use ob_ws::LaunchRole;

use crate::agent_invocation::{InvocationError, Vars, invoke};
use crate::claude_host::{self, Joined};
use crate::failure::Failure;
use crate::layout::{ORCHESTRATION, can_resume};
use crate::state::{read_workspace, repo_names};
use crate::supervisor::{Outcome, Recorded, Run, Supervisor};
use crate::{Ctx, Io, ctx_of};

/// Set to run the agent as a plain child with no supervisor; `relaunch` then reopens the tab instead.
const NO_SUPERVISOR_ENV: &str = "OVERBRIDGE_NO_SUPERVISOR";
const USAGE: &str = "usage: overbridge claude <name> [--role check-wake] [-- claude args]";

pub use ob_launch::OrchestrationLaunch;
pub(crate) use ob_launch::{first_session_args, process_env};

fn say(ctx: &mut Ctx<'_>, line: &str) {
    drop(writeln!(ctx.err, "{line}"));
}

fn io_failure(fault: &std::io::Error) -> Failure {
    Failure::say(fault.to_string())
}

/// What an orchestration tab's session starts with: the settings written, the env the loop adds and the argv over `extra`.
fn launch_of(
    ctx: &mut Ctx<'_>,
    tab: &str,
    first: Vec<String>,
    inherited: &Vars,
) -> Result<OrchestrationLaunch, Failure> {
    ob_launch::launch_of(&mut ctx.site(), tab, first, inherited)
}

/// The launch `overbridge claude` makes for orchestration tab `tab` with `extra`, for tests and callers that run it themselves.
///
/// # Errors
/// The root config cannot be read or a settings file cannot be written.
pub fn orchestration_launch(
    env: &Env,
    io: &mut Io<'_>,
    tab: &str,
    extra: &[String],
    inherited: &Vars,
) -> Result<OrchestrationLaunch, InvocationError> {
    launch_of(
        &mut ctx_of(env, io),
        tab,
        first_session_args(tab, extra),
        inherited,
    )
    .map_err(InvocationError::of)
}

/// Whether the agent ended on a signal that closes its tab or workspace.
fn stopped(signal: Option<&str>) -> bool {
    signal.is_some_and(|name| STOP_SIGNALS.contains(&name))
}

/// A fresh session each time one ends, so the tab always has one; `extra` and launch triage apply to the first only. A hang-up or
/// terminate signal (closed tab or session) ends the loop.
fn orchestrate(ctx: &mut Ctx<'_>, tab: &str, extra: &[String]) -> Result<i32, Failure> {
    let inherited = process_env();
    let mut sup = Supervisor::new().map_err(|fault| io_failure(&fault))?;
    let mut wanted = first_session_args(tab, extra);
    let mut streak = 0;

    loop {
        // a session obd hosts holds the tab's lock: show it rather than wait for it
        if let Some(api) = ctx.host {
            match claude_host::join(ctx, api, tab) {
                Some(Joined::Closed(code)) => return Ok(code),
                // no second look: a session that cannot be shown would be joined over and over
                Some(Joined::Ended) => wanted = Vec::new(),
                None => {}
            }
        }
        let started = Instant::now();
        let launch = launch_of(ctx, tab, wanted, &inherited)?;
        let cwd = ctx.env.root.clone();
        let argv = ob_launch::locked(&ob_launch::own_command(ctx.var), tab, &launch.argv);
        let run = Run {
            cmd: &argv,
            cwd: &cwd,
            env: &launch.env,
        };

        match sup.run(&run, None).map_err(|fault| io_failure(&fault))? {
            Outcome::Closed(code) => return Ok(code),
            Outcome::Ran(ran) if stopped(ran.signal.as_deref()) => return Ok(1),
            Outcome::Ran(_) => {}
        }
        let next = restart_after(started.elapsed(), streak);

        say(ctx, &fresh_session_line(tab, next));
        streak = next.streak;

        if let Some(code) = sup.pause(next.delay) {
            return Ok(code);
        }
        wanted = Vec::new();
    }
}

/// What the orchestrator says as it starts its next session.
fn fresh_session_line(tab: &str, next: RestartPlan) -> String {
    if next.delay.is_zero() {
        return format!("{tab}: claude exited. Starting a fresh session");
    }

    format!(
        "{tab}: claude exited quickly {} times in a row. Starting a fresh session in {}s",
        next.streak,
        next.delay.as_secs()
    )
}

/// Whether `ws` has a conversation its agent can resume.
fn resumable(ctx: &Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    let record = read_workspace(ctx, ws)?;

    Ok(can_resume(ctx, ws, &repo_names(&record)?))
}

/// What the supervisor does after the agent ran once.
enum Step {
    Done(i32),
    Again {
        wanted: Vec<String>,
        streak: u32,
        wait: Duration,
    },
}

/// A request to relaunch starts the agent again fresh of the streak; else it follows `after_agent_exit`.
fn next_step(
    ctx: &mut Ctx<'_>,
    ws: &str,
    ran: &crate::supervisor::Ran,
    elapsed: Duration,
    (streak, role): (u32, &mut LaunchRole),
) -> Step {
    let meta = ctx.env.meta();

    // only obd can hold a waiting change for rest; a leftover one must not restart an agent here
    let request = take_relaunch_request(&meta, ws, now_ms()).filter(|found| !found.when_idle);

    if let Some(request) = request {
        say(ctx, &format!("{ws}: relaunching the agent"));
        *role = LaunchRole::Implementer;

        return Step::Again {
            wanted: relaunch_extra(&request),
            streak: 0,
            wait: Duration::ZERO,
        };
    }
    let facts = ExitFacts {
        elapsed,
        streak,
        ended_for_good: ended_for_good(&meta, ws),
        signal: ran.signal.clone(),
    };

    match after_agent_exit(&facts) {
        AfterExit::Stop => Step::Done(ran.code),
        AfterExit::Restart {
            streak,
            delay,
            args,
        } => {
            let how = ran.signal.clone().unwrap_or_else(|| ran.code.to_string());
            let after = if delay.is_zero() {
                String::new()
            } else {
                format!(" in {}s", delay.as_secs())
            };

            say(
                ctx,
                &format!("{ws}: the agent exited ({how}). Starting it again{after}"),
            );

            Step::Again {
                wanted: args,
                streak,
                wait: delay,
            }
        }
    }
}

/// Why an agent did not start: the launch could not be built, or the child could not be spawned.
struct NotStarted(String);

impl std::fmt::Display for NotStarted {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str(&self.0)
    }
}

/// One start of `ws`'s agent: what it ran, or why it could not start.
fn start(
    ctx: &mut Ctx<'_>,
    ws: &str,
    (role, args): (LaunchRole, &[String]),
    inherited: &Vars,
    sup: &mut Supervisor,
) -> Result<Outcome, NotStarted> {
    let launch = invoke(ctx, ws, role, args, inherited)
        .map_err(|fault| NotStarted(InvocationError::of(fault).to_string()))?;
    let run = Run {
        cmd: &launch.cmd,
        cwd: &launch.cwd,
        env: &launch.env,
    };
    let meta = ctx.env.meta();
    let recorded = Recorded { meta: &meta, ws };

    sup.run(&run, Some(recorded))
        .map_err(|fault| NotStarted(fault.to_string()))
}

/// Retry a launch that could not start (missing folder, failing dev shell) without ending the supervisor, which
/// would close the pane and leave a tab with no agent.
///
/// Waits the longer of backoff and [`SPAWN_RETRY`], then repeats the first launch. Returns the streak to go on
/// with, or the exit code if the pane closed meanwhile.
fn retry_later(
    ctx: &mut Ctx<'_>,
    ws: &str,
    fault: &NotStarted,
    (elapsed, streak): (Duration, u32),
    sup: &mut Supervisor,
) -> Result<u32, i32> {
    let failed = restart_after(elapsed, streak);
    let wait = failed.delay.max(SPAWN_RETRY);

    say(
        ctx,
        &format!(
            "{ws}: the agent did not start ({fault}). Trying again in {}s",
            wait.as_secs()
        ),
    );

    sup.pause(wait).map_or(Ok(failed.streak), Err)
}

/// The supervisor of a workspace's agent.
fn supervise(
    ctx: &mut Ctx<'_>,
    ws: &str,
    mut role: LaunchRole,
    extra: &[String],
) -> Result<i32, Failure> {
    let inherited = process_env();
    let mut sup = Supervisor::new().map_err(|fault| io_failure(&fault))?;
    let mut wanted = extra.to_vec();
    let mut streak = 0;

    loop {
        let started = Instant::now();
        // a state file that cannot be read right now must not end the supervisor: start without resuming
        let args = launch_args(&wanted, resumable(ctx, ws).unwrap_or(false), extra);
        let ran = match start(ctx, ws, (role, &args), &inherited, &mut sup) {
            Ok(Outcome::Closed(code)) => return Ok(code),
            Ok(Outcome::Ran(ran)) => ran,
            Err(fault) => {
                match retry_later(ctx, ws, &fault, (started.elapsed(), streak), &mut sup) {
                    Ok(next) => streak = next,
                    Err(code) => return Ok(code),
                }
                wanted = extra.to_vec();

                continue;
            }
        };

        match next_step(ctx, ws, &ran, started.elapsed(), (streak, &mut role)) {
            Step::Done(code) => return Ok(code),
            Step::Again {
                wanted: next,
                streak: counted,
                wait,
            } => {
                if let Some(code) = sup.pause(wait) {
                    return Ok(code);
                }
                wanted = next;
                streak = counted;
            }
        }
    }
}

/// The agent as a plain child, with no supervisor.
fn unsupervised(
    ctx: &mut Ctx<'_>,
    ws: &str,
    role: LaunchRole,
    first: &[String],
    inherited: &Vars,
) -> Result<i32, Failure> {
    let launch = invoke(ctx, ws, role, first, inherited)?;
    let mut command = std::process::Command::new(launch.cmd.first().map_or("", String::as_str));
    let status = ob_spawn::scrub_command(&mut command)
        .args(launch.cmd.get(1..).unwrap_or_default())
        .current_dir(&launch.cwd)
        .envs(&launch.env)
        .status()
        .map_err(|fault| io_failure(&fault))?;

    Ok(status.code().unwrap_or(1))
}

/// Launch the agent of workspace `ws` in its folder, under the session host when it takes it (`claude`).
fn workspace(
    ctx: &mut Ctx<'_>,
    ws: &str,
    role: LaunchRole,
    extra: &[String],
) -> Result<i32, Failure> {
    let inherited = process_env();
    let plain = (ctx.var)(NO_SUPERVISOR_ENV).is_some_and(|value| !value.is_empty());
    let first = launch_args(extra, resumable(ctx, ws)?, extra);

    if plain {
        return unsupervised(ctx, ws, role, &first, &inherited);
    }

    if let Some(api) = ctx.host
        && let Some(code) = claude_host::attempt(ctx, api, ws, (role, &first), &inherited)?
    {
        return Ok(code);
    }

    supervise(ctx, ws, role, extra)
}

/// The role `words` ask for with a leading `--role`, and the words after it.
fn role_words<'words>(
    words: &'words [&'words str],
) -> Result<(LaunchRole, &'words [&'words str]), Failure> {
    match words {
        ["--role", "check-wake", rest @ ..] => Ok((LaunchRole::CheckWake, rest)),
        ["--role", ..] => Err(Failure::say(USAGE)),
        _ => Ok((LaunchRole::Implementer, words)),
    }
}

/// `overbridge claude <name> [-- claude args]`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let Some((name, rest)) = words.split_first() else {
        return Err(Failure::say(USAGE));
    };
    let (role, rest) = role_words(rest)?;
    let extra: Vec<String> = rest
        .strip_prefix(&["--"])
        .unwrap_or(rest)
        .iter()
        .map(|word| (*word).to_owned())
        .collect();

    match ORCHESTRATION.iter().find(|(tab, _)| tab == name) {
        Some((tab, Some(pane))) => Err(Failure::say(format!(
            "{tab} runs `overbridge {pane}`, not Claude"
        ))),
        Some((tab, None)) => orchestrate(ctx, tab, &extra),
        None => workspace(ctx, name, role, &extra),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use ob_pty::supervise::{RelaunchRequest, SessionMode, write_relaunch_request};

    use super::*;

    #[rstest]
    #[case::hang_up(Some("SIGHUP"), true)]
    #[case::terminate(Some("SIGTERM"), true)]
    #[case::kill(Some("SIGKILL"), true)]
    #[case::crash(Some("SIGSEGV"), false)]
    #[case::exit(None, false)]
    fn only_a_closing_signal_ends_the_orchestrator(
        #[case] signal: Option<&str>,
        #[case] want: bool,
    ) {
        assert_eq!(stopped(signal), want);
    }

    struct NoTmux;

    impl ob_mux::Exec for NoTmux {
        fn run(&self, _cmd: &[String]) -> ob_mux::exec::Outcome {
            ob_mux::exec::Outcome::default()
        }
    }

    #[test]
    fn a_relaunch_request_drops_the_launch_role_and_a_waiting_one_is_ignored() {
        let root = tempfile::tempdir().expect("temp dir");
        let env = Env {
            root: root.path().to_path_buf(),
            cwd: root.path().to_path_buf(),
            name: None,
        };
        let request = RelaunchRequest {
            session: SessionMode::Fresh,
            prompt: "go".to_owned(),
            requested_at_ms: now_ms(),
            when_idle: false,
        };
        std::fs::create_dir_all(env.meta()).expect("meta dir");
        write_relaunch_request(&env.meta(), "w1", &request).expect("request written");
        let mux = ob_mux::tmux::Client::new(NoTmux, ob_mux::tmux::Options::default());
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
            mux: &mux,
            var: &|_| None,
            host: None,
            obd: None,
            stdin: &String::new,
            before_window: &|| Ok(()),
        };
        let ran = crate::supervisor::Ran {
            code: 0,
            signal: None,
        };
        let mut role = LaunchRole::CheckWake;

        next_step(
            &mut ctx_of(&env, &mut io),
            "w1",
            &ran,
            Duration::ZERO,
            (0, &mut role),
        );

        assert_eq!(role, LaunchRole::Implementer);

        let waiting = RelaunchRequest {
            when_idle: true,
            ..request
        };
        write_relaunch_request(&env.meta(), "w1", &waiting).expect("request written");
        role = LaunchRole::CheckWake;
        next_step(
            &mut ctx_of(&env, &mut io),
            "w1",
            &ran,
            Duration::ZERO,
            (0, &mut role),
        );

        assert_eq!(role, LaunchRole::CheckWake);
    }
}
