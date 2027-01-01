//! The launch of `ws`'s agent as the JSON the GUI's terminal runs (`GET /ws/<ws>/spawn/agent`, schema `gui-spawn`).
//!
//! The spec is `first_launch_in`'s `spawn_spec`, whose goldens are frozen recordings.
//! Orchestration tabs running a program have one too: `@root` is the orchestrator's Claude, `@explore` is `overbridge explore`, both started in the root.

use serde_json::{Value, json};

use ob_pty::policy::CONTINUE_FLAG;

use crate::failure::Failure;
use crate::invocation::{AgentInvocation, Vars, first_launch_in};
use crate::locked::locked;
use crate::orchestration::first_launch_of;
use crate::site::{Site, on_path};

const ROOT_TAB: &str = "@root";
const EXPLORE_TAB: &str = "@explore";

#[must_use]
pub fn is_orchestration_session(name: &str) -> bool {
    matches!(name, ROOT_TAB | EXPLORE_TAB)
}

fn orchestration_spec(site: &mut Site<'_>, tab: &str, inherited: &Vars) -> Result<Value, Failure> {
    let root = site.env.root.clone();

    if tab == EXPLORE_TAB {
        return Ok(json!({ "argv": ["overbridge", "explore"], "env": {}, "cwd": root }));
    }
    let launch = first_launch_of(site, tab, inherited)?;

    let argv = guarded(site.var, tab, launch.argv);

    Ok(json!({ "argv": argv, "env": launch.env, "cwd": root }))
}

/// The caller may be `obd`, so `ob` is looked up; with none installed the agent has no tool server either, which the launch already warns about.
fn guarded(var: &dyn Fn(&str) -> Option<String>, ws: &str, cmd: Vec<String>) -> Vec<String> {
    let ob = var("OVERBRIDGE_OB")
        .filter(|text| !text.is_empty())
        .or_else(|| on_path("ob", var).map(|path| path.display().to_string()));

    match ob {
        Some(ob) => locked(&[ob], ws, &cmd),
        None => cmd,
    }
}

/// For a workspace's agent or an orchestration tab, over the env the agent will start in.
///
/// # Errors
/// The workspace or the root config cannot be read, a file cannot be written, or a repo's config or dev shell fails.
pub fn spawn_spec(site: &mut Site<'_>, ws: &str, process_env: &Vars) -> Result<Value, Failure> {
    if is_orchestration_session(ws) {
        return orchestration_spec(site, ws, process_env);
    }

    let mut launch = first_launch_in(site, ws, &[], process_env)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    launch.cmd = guarded(site.var, ws, launch.cmd);

    Ok(launch.spawn_spec())
}

/// The stream-json protocol a host drives over pipes, permission asks included.
const STREAM_FLAGS: [&str; 10] = [
    "-p",
    "--input-format",
    "stream-json",
    "--output-format",
    "stream-json",
    "--verbose",
    "--include-partial-messages",
    "--replay-user-messages",
    "--permission-prompt-tool",
    "stdio",
];

const PREVIEW_FORMAT: &str = "CLAUDE_CODE_QUESTION_PREVIEW_FORMAT";

/// The thread draws a call as one line that leads with why it was made.
const REASONS: &str = "Give every Bash, REPL and Agent call a `description`: a few plain words on \
why you make the call, not what the command is.";

/// Claude keeps one appended prompt, so ours joins one already there. A prompt appended from a
/// file is left alone, since the two forms cannot be given together.
fn with_reasons(mut cmd: Vec<String>) -> Vec<String> {
    if cmd
        .iter()
        .any(|arg| arg.starts_with("--append-system-prompt-file"))
    {
        return cmd;
    }
    let flag = cmd.iter().rposition(|arg| {
        arg == "--append-system-prompt" || arg.starts_with("--append-system-prompt=")
    });
    let at = flag.map(|at| match cmd.get(at).map(String::as_str) {
        Some("--append-system-prompt") => at.saturating_add(1),
        _ => at,
    });
    match at.and_then(|at| cmd.get_mut(at)) {
        Some(prompt) => {
            prompt.push_str("\n\n");
            prompt.push_str(REASONS);
        }
        None => cmd.extend(["--append-system-prompt".to_owned(), REASONS.to_owned()]),
    }

    cmd
}

/// The workspace's own launch, driven over pipes instead of a terminal. `fresh` starts a new
/// conversation instead of resuming the latest.
///
/// # Errors
/// As [`spawn_spec`].
pub fn chat_spec(
    site: &mut Site<'_>,
    ws: &str,
    fresh: bool,
    process_env: &Vars,
) -> Result<AgentInvocation, Failure> {
    let extra: Vec<String> = STREAM_FLAGS
        .into_iter()
        .chain((!fresh).then_some(CONTINUE_FLAG))
        .map(str::to_owned)
        .collect();
    let mut launch = first_launch_in(site, ws, &extra, process_env)
        .map_err(|fault| Failure::say(fault.to_string()))?;
    launch.cmd = guarded(site.var, ws, with_reasons(launch.cmd));
    // without it an agent over pipes sends no option previews
    if !process_env.contains_key(PREVIEW_FORMAT) {
        launch
            .env
            .entry(PREVIEW_FORMAT.to_owned())
            .or_insert_with(|| "markdown".to_owned());
    }

    Ok(launch)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    #[test]
    fn the_ask_for_reasons_joins_a_prompt_already_appended() {
        let words = |args: &[&str]| args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
        let joined = format!("admin\n\n{REASONS}");

        let one_word = format!("--append-system-prompt={joined}");

        assert_eq!(
            [
                with_reasons(words(&["claude"])),
                with_reasons(words(&["claude", "--append-system-prompt", "admin"])),
                with_reasons(words(&["claude", "--append-system-prompt=admin"])),
                with_reasons(words(&["claude", "--append-system-prompt-file", "p.md"])),
                with_reasons(words(&[
                    "claude",
                    "--append-system-prompt",
                    "first",
                    "--append-system-prompt",
                    "admin",
                ])),
            ],
            [
                words(&["claude", "--append-system-prompt", REASONS]),
                words(&["claude", "--append-system-prompt", &joined]),
                words(&["claude", &one_word]),
                words(&["claude", "--append-system-prompt-file", "p.md"]),
                words(&[
                    "claude",
                    "--append-system-prompt",
                    "first",
                    "--append-system-prompt",
                    &joined,
                ]),
            ]
        );
    }

    use super::*;

    #[test]
    fn the_spec_starts_the_agent_behind_the_lock() {
        let var = |name: &str| (name == "OVERBRIDGE_OB").then(|| "/opt/ob".to_owned());

        assert_eq!(
            guarded(&var, "w", vec!["claude".to_owned()]),
            ["/opt/ob", "agent-exec", "w", "--", "claude"]
        );
    }
}
