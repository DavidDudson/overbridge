//! `<meta>/agent/<ws>.calls/`: one marker per open tool call of the main agent or a subagent, and the card's action derived from
//! them. Hooks of parallel calls run at once, so a caller holds [`lock`] while it changes the markers and writes the card.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_fs::{LockPolicy, StateLock, SystemPace};
use serde_json::{Value, json};

use crate::classify::action_of;
use crate::session::{continuing_end, is_background};
use crate::tooling::marker_name;
use crate::util::{plain_dir, str_field};

/// Tools whose call only waits on other work: the agent making it is not working.
const WAIT_TOOLS: [&str; 3] = ["Agent", "Task", "Poll"];

/// Tools that only hold other calls: what runs inside says whether the agent is working.
const WRAPPER_TOOLS: [&str; 1] = ["REPL"];

/// A call older than this is one whose end the hook never saw.
const CALL_MAX_MS: u64 = 30 * 60_000;

/// The main agent's flag file, set from its `Stop` to its next prompt or call. No marker name holds a dot.
const STOPPED: &str = ".stopped";

/// The main agent's id in a marker.
const MAIN: &str = "";

/// One call still running.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Open {
    agent: String,
    tool: String,
    action: Option<String>,
    since: u64,
}

impl Open {
    fn is_check(&self) -> bool {
        self.action
            .as_deref()
            .is_some_and(|action| action.starts_with("checking:"))
    }
}

fn dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.calls"))
}

/// Holds off the other hooks of `ws`; none when it cannot be had in time, and the caller carries on without it.
pub(crate) fn lock(meta: &Path, ws: &str) -> Option<StateLock> {
    let policy = LockPolicy::new(
        Duration::from_millis(500),
        Duration::from_secs(5),
        Duration::from_millis(2),
    );
    let file = meta.join("agent").join(format!("{ws}.calls.lock"));

    StateLock::acquire(&file, policy, &SystemPace).ok()
}

/// The id of the agent making the call, as a marker holds it.
fn agent_of(input: &Value) -> String {
    str_field(input, "agent_id")
        .filter(|id| !id.is_empty())
        .map_or_else(String::new, marker_name)
}

/// Mark, or unmark, what `event` starts and ends.
pub(crate) fn record(meta: &Path, ws: &str, event: &str, input: &Value, now: u64) {
    let agent = agent_of(input);
    let dir = dir(meta, ws);

    match event {
        "PreToolUse" => {
            if agent == MAIN {
                drop(fs::remove_file(dir.join(STOPPED)));
            }

            drop(mark(&dir, &agent, input, now));
        }
        "PostToolUse" | "PostToolUseFailure" => {
            if agent == MAIN {
                drop(fs::remove_file(dir.join(STOPPED)));
            }

            forget(meta, ws, input);

            if let Some(id) = stopped_agent(event, input) {
                forget_agent(&dir, &marker_name(id));
            }
        }
        "UserPromptSubmit" => {
            drop(fs::remove_file(dir.join(STOPPED)));
            forget_agent(&dir, MAIN);
        }
        "Stop" => {
            forget_agent(&dir, MAIN);
            drop(plain_dir(&dir).and_then(|()| fs::write(dir.join(STOPPED), "")));
        }
        "PermissionDenied" => forget(meta, ws, input),
        "PostToolBatch" => forget_batch(&dir, input),
        "Interrupt" => interrupt(meta, ws, &dir),
        "SubagentStop" if agent != MAIN => forget_agent(&dir, &agent),
        "SessionStart" if str_field(input, "source") != Some("compact") => {
            drop(fs::remove_dir_all(dir));
        }
        "SessionEnd" if !continuing_end(str_field(input, "reason")) => {
            drop(fs::remove_dir_all(dir));
        }
        _ => {}
    }
}

fn forget_batch(dir: &Path, input: &Value) {
    for id in batch_ids(input) {
        drop(fs::remove_file(dir.join(marker_name(id))));
    }
}

fn interrupt(meta: &Path, ws: &str, dir: &Path) {
    for (file, open) in markers(dir) {
        if !is_background(meta, ws, &open.agent) {
            drop(fs::remove_file(file));
        }
    }

    drop(plain_dir(dir).and_then(|()| fs::write(dir.join(STOPPED), "")));
}

pub(crate) fn batch_ids(input: &Value) -> impl Iterator<Item = &str> {
    input
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|call| str_field(call, "tool_use_id"))
}

pub(crate) fn stopped_agent<'a>(event: &str, input: &'a Value) -> Option<&'a str> {
    if event != "PostToolUse" || str_field(input, "tool_name") != Some("TaskStop") {
        return None;
    }

    str_field(input.get("tool_input")?, "task_id").filter(|id| !id.is_empty())
}

pub(crate) fn launched_agent<'a>(event: &str, input: &'a Value) -> Option<&'a str> {
    if event != "PostToolUse" || !matches!(str_field(input, "tool_name"), Some("Agent" | "Task")) {
        return None;
    }

    let response = input.get("tool_response")?;

    if str_field(response, "status") != Some("async_launched") {
        return None;
    }

    str_field(response, "agentId").filter(|id| !id.is_empty())
}

fn mark(dir: &Path, agent: &str, input: &Value, now: u64) -> std::io::Result<()> {
    let tool = str_field(input, "tool_name");
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let action = action_of(
        tool,
        str_field(tool_input, "command"),
        str_field(tool_input, "skill"),
    );
    let marker =
        json!({"agent": agent, "tool": tool.unwrap_or(""), "action": action, "since": now});
    let id = str_field(input, "tool_use_id").unwrap_or("");

    plain_dir(dir)?;
    fs::write(dir.join(marker_name(id)), marker.to_string())
}

/// Unmark the call of `input`: it ended, or was refused before it ran.
pub(crate) fn forget(meta: &Path, ws: &str, input: &Value) {
    let id = str_field(input, "tool_use_id").unwrap_or("");

    drop(fs::remove_file(dir(meta, ws).join(marker_name(id))));
}

fn read(file: &Path) -> Option<Open> {
    let raw: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;

    Some(Open {
        agent: str_field(&raw, "agent")?.to_owned(),
        tool: str_field(&raw, "tool")?.to_owned(),
        action: str_field(&raw, "action").map(str::to_owned),
        since: raw.get("since")?.as_u64()?,
    })
}

fn markers(dir: &Path) -> impl Iterator<Item = (PathBuf, Open)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| read(&entry.path()).map(|open| (entry.path(), open)))
}

fn forget_agent(dir: &Path, agent: &str) {
    for (file, open) in markers(dir) {
        if open.agent == agent {
            drop(fs::remove_file(file));
        }
    }
}

/// The action the card of `ws` shows and when it began, with `subagents` running.
pub(crate) fn shown(
    meta: &Path,
    ws: &str,
    subagents: &[String],
    now: u64,
) -> Option<(String, u64)> {
    let dir = dir(meta, ws);
    let open: Vec<Open> = markers(&dir)
        .map(|(_, open)| open)
        .filter(|open| now.saturating_sub(open.since) < CALL_MAX_MS)
        .collect();
    let main = (!dir.join(STOPPED).exists()).then_some(MAIN);
    let actors: Vec<&str> = main
        .into_iter()
        .chain(subagents.iter().map(String::as_str))
        .collect();

    pick(&open, &actors)
}

/// Waiting on a check only when every agent is blocked: the oldest open check then. Else the newest call that is not one.
fn pick(open: &[Open], actors: &[&str]) -> Option<(String, u64)> {
    let blocked = |agent: &str| {
        let mut calls = open
            .iter()
            .filter(|call| call.agent == agent && !WRAPPER_TOOLS.contains(&call.tool.as_str()))
            .peekable();

        calls.peek().is_some()
            && calls.all(|call| call.is_check() || WAIT_TOOLS.contains(&call.tool.as_str()))
    };
    let working = actors
        .iter()
        .copied()
        .chain(open.iter().map(|call| call.agent.as_str()))
        .any(|agent| !blocked(agent));
    let check = open
        .iter()
        .filter(|call| call.is_check())
        .min_by_key(|call| call.since);
    let call = match check {
        Some(check) if !working => Some(check),
        _ => open
            .iter()
            .filter(|call| !call.is_check())
            .max_by_key(|call| call.since),
    }?;

    Some((call.action.clone()?, call.since))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn call(agent: &str, tool: &str, action: &str, since: u64) -> Open {
        Open {
            agent: agent.to_owned(),
            tool: tool.to_owned(),
            action: Some(action.to_owned()),
            since,
        }
    }

    #[rstest]
    #[case::two_checks(
        &[("", "Bash", "checking:lint", 1), ("", "Bash", "checking:test", 2)],
        &[""],
        Some(("checking:lint", 1))
    )]
    #[case::a_call_beside_a_check_in_one_agent(
        &[("", "Bash", "checking:lint", 1), ("", "Read", "Read", 2)],
        &[""],
        Some(("Read", 2))
    )]
    #[case::a_thinking_subagent(&[("", "Bash", "checking:lint", 1)], &["", "a"], None)]
    #[case::a_working_main(&[("a", "Bash", "checking:lint", 1)], &["", "a"], None)]
    #[case::main_waits_on_a_checking_subagent(
        &[("", "Agent", "Agent", 1), ("a", "Bash", "checking:lint", 2)],
        &["", "a"],
        Some(("checking:lint", 2))
    )]
    #[case::a_stopped_main(&[("a", "Bash", "checking:lint", 1)], &["a"], Some(("checking:lint", 1)))]
    #[case::a_check_inside_a_script(
        &[("", "REPL", "REPL", 1), ("", "Bash", "checking:lint", 2)],
        &[""],
        Some(("checking:lint", 2))
    )]
    #[case::a_script_alone_is_work(
        &[("", "REPL", "REPL", 1), ("a", "Bash", "checking:lint", 2)],
        &["", "a"],
        Some(("REPL", 1))
    )]
    #[case::nothing_open(&[], &[""], None)]
    fn the_action_of_open_calls(
        #[case] open: &[(&str, &str, &str, u64)],
        #[case] actors: &[&str],
        #[case] want: Option<(&str, u64)>,
    ) {
        let open: Vec<Open> = open
            .iter()
            .map(|&(agent, tool, action, since)| call(agent, tool, action, since))
            .collect();

        assert_eq!(
            pick(&open, actors),
            want.map(|(action, since)| (action.to_owned(), since))
        );
    }
}
