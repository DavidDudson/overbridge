//! Record one hook payload: the order of `recordHook` in `src/agent-hook.ts`, for the events `dispatch` routes here.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::classify::is_check_command;
use crate::denial::failure_denial;
use crate::env::Env;
use crate::gh::{gh_writes, invalidate_path};
use crate::history::{MAX_FILE_BYTES, append_trim, claude_record, enrich, store_file};
use crate::refresh::{cache_stale, claim};
use crate::state::{State, activity_action, next_state, read_state, record_state, waiting_tool};
use crate::timing::{self, Timer};
use crate::util::str_field;
use crate::{edits, origin, tooling, turn};

/// What the hook needs from outside the process; tests pass fakes.
pub struct Ports<'a> {
    /// Epoch milliseconds.
    pub now: &'a dyn Fn() -> u64,
    /// `POST` the path to the server with an 800 ms limit.
    pub post: &'a dyn Fn(&str) -> bool,
    /// Ask the server to refresh the workspace's top cache; false when none took it.
    pub notify_refresh: &'a dyn Fn(&str) -> bool,
    /// Start `top refresh` for the workspace.
    pub spawn_refresh: &'a dyn Fn(&str),
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ports").finish_non_exhaustive()
    }
}

fn compact_marker(meta: &Path, ws: &str) -> std::path::PathBuf {
    meta.join("agent").join(format!("{ws}.compact"))
}

fn history(env: &Env, meta: &Path, ws: &str, event: &str, input: &Value, now: u64) {
    if let Some(mut record) = claude_record(input, now) {
        enrich(&mut record, input);
        drop(append_trim(
            &store_file(meta, "history", ws),
            &Value::Object(record),
            MAX_FILE_BYTES,
        ));
    }

    if event == "PostToolUseFailure"
        && let Some(denial) = failure_denial(input, now)
    {
        drop(append_trim(
            &store_file(meta, "history", ws),
            &denial,
            MAX_FILE_BYTES,
        ));
    }

    let _ = env;
}

fn bookkeeping(
    env: &Env,
    meta: &Path,
    ws: &str,
    event: &str,
    input: &Value,
    ports: &Ports<'_>,
    timer: &mut Timer,
) {
    let tool = str_field(input, "tool_name");
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let command = str_field(tool_input, "command");
    let id = str_field(input, "tool_use_id").unwrap_or("");
    let source = str_field(input, "source");
    let named = env.name.is_some();

    if tool == Some("Bash") {
        if event == "PreToolUse" && command.is_some_and(|c| !is_check_command(c)) {
            drop(tooling::mark(meta, ws, id));
        } else if matches!(event, "PostToolUse" | "PostToolUseFailure") {
            tooling::clear(meta, ws, id);
        }
    }

    drop(turn::record(meta, ws, event, tool, source));

    if event == "PostToolUse" && named {
        drop(edits::record(&env.root, meta, ws, input));
    }

    if event == "PostToolUse"
        && tool == Some("Bash")
        && let (Some(command), Some(name)) = (command, env.name.as_deref())
        && let Some(numbers) = gh_writes(command)
    {
        timer.run("server", || (ports.post)(&invalidate_path(name, &numbers)));
    }

    if named && matches!(event, "SessionStart" | "PostToolUse") {
        drop(origin::record(meta, ws, event, input, (ports.now)()));
    }

    if event == "SessionStart" && !matches!(source, Some("resume" | "compact")) {
        drop(fs::remove_dir_all(
            meta.join("agent").join(format!("{ws}.sub")),
        ));
    }
}

fn state(meta: &Path, ws: &str, event: &str, input: &Value, now: u64, timer: &mut Timer) {
    let current = if matches!(event, "Notification" | "PreToolUse") {
        read_state(meta, ws, now)
    } else {
        None
    };
    let Some(next) = next_state(event, input, current) else {
        return;
    };
    let tool = if next == State::Waiting {
        waiting_tool(input)
    } else {
        None
    };
    let activity = activity_action(event, input);

    timer.run("state", || {
        drop(record_state(
            meta,
            ws,
            next,
            now,
            None,
            tool.as_deref(),
            activity.as_ref(),
        ));
    });
}

/// Record `input` for the workspace in `env`; prints nothing. Never fails: a status hook must not get in the agent's way.
pub fn run(env: &Env, input: &Value, ports: &Ports<'_>, timer: &mut Timer) {
    let Some(ws) = env.ws() else {
        return;
    };
    let meta = env.meta();
    let event = str_field(input, "hook_event_name").unwrap_or("");
    let now = (ports.now)();

    timer.payload(Some(event), str_field(input, "tool_name"));

    if event == "PostToolUse" {
        drop(fs::remove_file(compact_marker(&meta, ws)));
    }

    timer.run("history", || history(env, &meta, ws, event, input, now));
    bookkeeping(env, &meta, ws, event, input, ports, timer);
    state(&meta, ws, event, input, now, timer);

    if let Some(name) = env.name.as_deref()
        && cache_stale(&meta, name, (ports.now)())
        && !timer.run("refresh", || (ports.notify_refresh)(name))
        && claim(&meta, name, (ports.now)())
    {
        (ports.spawn_refresh)(name);
    }

    if env.timing {
        timing::append(&meta, ws, &timer.finish((ports.now)()));
    }
}
