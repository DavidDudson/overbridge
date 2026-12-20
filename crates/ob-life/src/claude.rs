//! `overbridge claude <name> [-- claude args]`: the supervisor of an agent's pane.
//!
//! A workspace's agent runs under obd's session host when one takes it, else here: started again when it exits on its own (resuming its
//! conversation, backing off when it keeps exiting quickly), started again on `overbridge relaunch`, and ended for good with the
//! pane. The orchestrator's tab runs a fresh session each time one ends.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use ob_cli::{Env, load_root_layers};
use ob_proc::tree::ORCHESTRATION_ENV;
use ob_pty::policy::{
    AfterExit, ExitFacts, RestartPlan, SPAWN_RETRY, STOP_SIGNALS, after_agent_exit, launch_args,
    restart_after,
};
use ob_pty::supervise::{ended_for_good, now_ms, relaunch_extra, take_relaunch_request};
use ob_ws::ORCHESTRATOR_LAUNCH_PROMPT;
use ob_ws::{CODE_MODE_ENV, code_mode_default, orchestrator_system_prompt, scaffold_orchestration};
use serde_json::Value;

use crate::add::SiteFiles;
use crate::agent_invocation::{InvocationError, Vars, invoke, mcp_json};
use crate::claude_host;
use crate::failure::Failure;
use crate::layout::{ORCHESTRATION, can_resume};
use crate::state::{agent_of, read_workspace, repo_names};
use crate::supervisor::{Outcome, Recorded, Run, Supervisor};
use crate::{Ctx, Io, ctx_of};

/// Set to run the agent as a plain child with no supervisor; `relaunch` then reopens the tab instead.
const NO_SUPERVISOR_ENV: &str = "OVERBRIDGE_NO_SUPERVISOR";
const USAGE: &str = "usage: overbridge claude <name> [-- claude args]";
const ROOT_TAB: &str = "@root";

/// What an orchestration tab's Claude is started with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestrationLaunch {
    /// The first session's arguments after the caller's.
    pub first: Vec<String>,
    /// The whole argv.
    pub argv: Vec<String>,
    /// The settings file it loads, which this wrote.
    pub settings: PathBuf,
    /// What the loop adds to this process's env.
    pub env: Vars,
}

/// The first session's args: unless they carry a prompt (a word that is not a flag, or anything after `--`), the orchestrator triages
/// every open PR as it opens.
fn first_session_args(tab: &str, extra: &[String]) -> Vec<String> {
    let has_prompt = extra
        .iter()
        .any(|word| word == "--" || !word.starts_with('-'));
    let mut args = extra.to_vec();

    if tab == ROOT_TAB && !has_prompt {
        args.push("--".to_owned());
        args.push(ORCHESTRATOR_LAUNCH_PROMPT.to_owned());
    }

    args
}

/// The orchestrator's `claude` argv: its settings (hooks and guard) and its brief appended to the system prompt.
fn orchestration_args(settings: &str, mcp: &str, prompt: &str, extra: &[String]) -> Vec<String> {
    [
        "claude",
        "--settings",
        settings,
        "--mcp-config",
        mcp,
        "--append-system-prompt",
        prompt,
    ]
    .iter()
    .map(|word| (*word).to_owned())
    .chain(extra.iter().cloned())
    .collect()
}

pub(crate) fn process_env() -> Vars {
    std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
        .collect()
}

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
    let root = ctx.env.root.clone();
    let layers = load_root_layers(&root.join("config.yml"))
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let (name, value) = code_mode_default(inherited.get(CODE_MODE_ENV).map(String::as_str));
    let mut env = Vars::from([(name, value)]);

    if let Some(mode) = layers
        .to_json()
        .pointer(&format!("/agentLaunch/claude/env/{CODE_MODE_ENV}"))
        .and_then(Value::as_str)
    {
        env.insert(CODE_MODE_ENV.to_owned(), mode.to_owned());
    }
    env.insert("OVERBRIDGE_NAME".to_owned(), String::new());
    env.insert(ORCHESTRATION_ENV.to_owned(), tab.to_owned());
    env.insert("OVERBRIDGE_ROOT".to_owned(), root.display().to_string());
    let files = SiteFiles::of(ctx);
    let site = files.site(&root, &root);
    let warned = RefCell::new(Vec::new());
    let warn = |text: &str| warned.borrow_mut().push(text.to_owned());
    let settings = scaffold_orchestration(&site, tab, &warn)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    let prompt = orchestrator_system_prompt(&site, &warn);

    for line in warned.take() {
        say(ctx, &line);
    }
    let argv = orchestration_args(
        &settings.display().to_string(),
        &mcp_json(ctx),
        &prompt,
        &first,
    );

    Ok(OrchestrationLaunch {
        first,
        argv,
        settings,
        env,
    })
}

/// What starts the orchestration tab `tab`'s Claude with `extra`.
///
/// It is the launch `overbridge claude` makes, for tests and for a
/// caller that runs it itself.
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

/// [`orchestration_launch`] over a command's context.
pub(crate) fn orchestration_launch_in(
    ctx: &mut Ctx<'_>,
    tab: &str,
    inherited: &Vars,
) -> Result<OrchestrationLaunch, Failure> {
    launch_of(ctx, tab, first_session_args(tab, &[]), inherited)
}

/// Whether the agent ended on a signal that closes its tab or workspace.
fn stopped(signal: Option<&str>) -> bool {
    signal.is_some_and(|name| STOP_SIGNALS.contains(&name))
}

/// The orchestrator's loop: a fresh session each time one ends, so the tab always has one. `extra` and the launch triage apply to the
/// first session only. A closed tab or session (a hang-up or terminate signal) ends the loop.
fn orchestrate(ctx: &mut Ctx<'_>, tab: &str, extra: &[String]) -> Result<i32, Failure> {
    let inherited = process_env();
    let mut sup = Supervisor::new().map_err(|fault| io_failure(&fault))?;
    let mut wanted = first_session_args(tab, extra);
    let mut streak = 0;

    loop {
        let started = Instant::now();
        let launch = launch_of(ctx, tab, wanted, &inherited)?;
        let cwd = ctx.env.root.clone();
        let run = Run {
            cmd: &launch.argv,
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
        return format!("{tab}: claude exited; starting a fresh session");
    }

    format!(
        "{tab}: claude exited quickly {} times in a row; starting a fresh session in {}s",
        next.streak,
        next.delay.as_secs()
    )
}

/// Whether `ws` has a conversation its agent can resume.
fn resumable(ctx: &Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    let record = read_workspace(ctx, ws)?;

    Ok(can_resume(
        ctx,
        ws,
        &repo_names(&record)?,
        &agent_of(&record)?,
    ))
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
    streak: u32,
) -> Step {
    let meta = ctx.env.meta();

    if let Some(request) = take_relaunch_request(&meta, ws, now_ms()) {
        say(ctx, &format!("{ws}: relaunching the agent"));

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
                &format!("{ws}: the agent exited ({how}); starting it again{after}"),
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
    args: &[String],
    inherited: &Vars,
    sup: &mut Supervisor,
) -> Result<Outcome, NotStarted> {
    let launch = invoke(ctx, ws, args, inherited)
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

/// Wait to start again after a launch that could not start (a folder not there yet, a dev shell failing).
///
/// That must not end the supervisor and close the pane, which would leave a tab with no agent: the next try is after the longer of the
/// backoff and [`SPAWN_RETRY`], and repeats the first launch. The streak to go on with, or the exit code when the pane closed meanwhile.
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
            "{ws}: the agent did not start ({fault}); trying again in {}s",
            wait.as_secs()
        ),
    );

    sup.pause(wait).map_or(Ok(failed.streak), Err)
}

/// The supervisor of a workspace's agent.
fn supervise(ctx: &mut Ctx<'_>, ws: &str, extra: &[String]) -> Result<i32, Failure> {
    let inherited = process_env();
    let mut sup = Supervisor::new().map_err(|fault| io_failure(&fault))?;
    let mut wanted = extra.to_vec();
    let mut streak = 0;

    loop {
        let started = Instant::now();
        // a state file that cannot be read right now must not end the supervisor: start without resuming
        let args = launch_args(&wanted, resumable(ctx, ws).unwrap_or(false), extra);
        let ran = match start(ctx, ws, &args, &inherited, &mut sup) {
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

        match next_step(ctx, ws, &ran, started.elapsed(), streak) {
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
    first: &[String],
    inherited: &Vars,
) -> Result<i32, Failure> {
    let launch = invoke(ctx, ws, first, inherited)?;
    let status = std::process::Command::new(launch.cmd.first().map_or("", String::as_str))
        .args(launch.cmd.get(1..).unwrap_or_default())
        .current_dir(&launch.cwd)
        .envs(&launch.env)
        .status()
        .map_err(|fault| io_failure(&fault))?;

    Ok(status.code().unwrap_or(1))
}

/// Launch the agent of workspace `ws` in its folder, under the session host when it takes it (`claude`).
fn workspace(ctx: &mut Ctx<'_>, ws: &str, extra: &[String]) -> Result<i32, Failure> {
    let inherited = process_env();
    let plain = (ctx.var)(NO_SUPERVISOR_ENV).is_some_and(|value| !value.is_empty());
    let first = launch_args(extra, resumable(ctx, ws)?, extra);

    if plain {
        return unsupervised(ctx, ws, &first, &inherited);
    }

    if let Some(api) = ctx.host
        && let Some(code) = claude_host::attempt(ctx, api, ws, &first, &inherited)?
    {
        return Ok(code);
    }

    supervise(ctx, ws, extra)
}

/// `overbridge claude <name> [-- claude args]`.
pub(crate) fn run(ctx: &mut Ctx<'_>, words: &[&str]) -> Result<i32, Failure> {
    let Some((name, rest)) = words.split_first() else {
        return Err(Failure::say(USAGE));
    };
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
        None => workspace(ctx, name, &extra),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[rstest]
    #[case::plain("@root", &[], &["--", ORCHESTRATOR_LAUNCH_PROMPT])]
    #[case::flags("@root", &["--continue"], &["--continue", "--", ORCHESTRATOR_LAUNCH_PROMPT])]
    #[case::a_flag_value_counts_as_a_prompt("@root", &["--model", "opus"], &["--model", "opus"])]
    #[case::a_word_is_a_prompt("@root", &["fix it"], &["fix it"])]
    #[case::dashes_start_a_prompt("@root", &["--", "say hi"], &["--", "say hi"])]
    #[case::other_tabs_get_no_triage("@other", &[], &[])]
    fn the_first_session_triages_unless_a_prompt_is_given(
        #[case] tab: &str,
        #[case] extra: &[&str],
        #[case] want: &[&str],
    ) {
        assert_eq!(first_session_args(tab, &words(extra)), words(want));
    }

    #[test]
    fn the_orchestrators_argv_carries_its_settings_and_brief() {
        assert_eq!(
            orchestration_args("/s.json", "{}", "brief", &words(&["--", "go"])),
            words(&[
                "claude",
                "--settings",
                "/s.json",
                "--mcp-config",
                "{}",
                "--append-system-prompt",
                "brief",
                "--",
                "go"
            ]),
        );
    }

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
}
