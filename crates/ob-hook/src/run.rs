//! Record one hook payload: the order of `recordHook` in `src/agent-hook.ts`, for the events `dispatch` routes here.

use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::classify::is_check_command;
use crate::denial::failure_denial;
use crate::env::{Env, Nudge};
use crate::gh::{gh_writes, invalidate_path};
use crate::history::{
    MAX_FILE_BYTES, append_trim, claude_record, enrich, is_not_found_error, store_file,
};
use crate::missing_path::{RealFs, missing_read, scope_for};
use crate::read_nudge::{FileStore, cd_advice, read_advice_for};
use crate::refresh::{cache_stale, claim};
use crate::repl_chain::chain_advice_for;
use crate::state::{State, activity_action, next_state, read_state, record_state, waiting_tool};
use crate::timing::{self, Timer};
use crate::util::str_field;
use crate::zero_comments::zero_comments_advice;
use crate::{edits, origin, tooling, turn};
use ob_shellview::shell_view;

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

/// What the hook prints: advice the agent reads after the call, never a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    /// `hookEventName`.
    pub event: &'static str,
    /// `additionalContext`.
    pub text: String,
}

impl Reply {
    /// The reply as `JSON.stringify` prints it.
    #[must_use]
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":{},"additionalContext":{}}}}}"#,
            Value::from(self.event),
            Value::from(self.text.as_str())
        )
    }

    /// Add `text` after what is there, on a new line; the event is then `PostToolUse`, as in TypeScript.
    fn append(reply: Option<Self>, text: &str) -> Self {
        Self {
            event: "PostToolUse",
            text: reply.map_or_else(|| text.to_owned(), |r| format!("{}\n{text}", r.text)),
        }
    }
}

fn scope(env: &Env, ws: &str, input: &Value) -> crate::missing_path::PathScope {
    scope_for(
        &env.root.to_string_lossy(),
        ws,
        str_field(input, "cwd"),
        &RealFs,
    )
}

fn history(env: &Env, meta: &Path, ws: &str, event: &str, input: &Value, now: u64) {
    if let Some(mut record) = claude_record(input, now) {
        enrich(&mut record, input, &|| scope(env, ws, input));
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
}

/// The advice for a finished Bash command: the leading `cd` and the read habits, one per line.
fn bash_advice(env: &Env, meta: &Path, ws: &str, input: &Value, now: u64) -> Option<String> {
    let command = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command")?;
    let view = shell_view(command);
    let cd = || {
        (!env.is_off(Nudge::Cd))
            .then(|| cd_advice(&view, env.project_dir.as_deref().unwrap_or("")))
            .flatten()
    };

    if is_check_command(command) {
        return cd();
    }

    let stdout = match input.get("tool_response").and_then(|r| r.get("stdout")) {
        None | Some(Value::Null) => "",
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return None,
    };
    let store = FileStore {
        file: meta.join("read-nudge").join(format!("{ws}.json")),
        now: &move || now,
    };
    let read = (!env.is_off(Nudge::Read))
        .then(|| read_advice_for(&view, stdout, &store))
        .flatten();
    let parts: Vec<String> = [cd(), read].into_iter().flatten().collect();

    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Every piece of advice a call earns, in the order TypeScript gives it.
fn advice(env: &Env, meta: &Path, ws: &str, event: &str, input: &Value, now: u64) -> Option<Reply> {
    let named = env.name.is_some();
    let tool = str_field(input, "tool_name");
    let mut reply: Option<Reply> = None;

    if event == "PostToolUseFailure"
        && named
        && !env.is_off(Nudge::MissingHint)
        && is_not_found_error(str_field(input, "error"))
    {
        let path = str_field(input.get("tool_input").unwrap_or(&Value::Null), "file_path");

        if let Some(missing) = missing_read(tool, path, &|| scope(env, ws, input), &RealFs) {
            reply = Some(Reply {
                event: "PostToolUseFailure",
                text: missing.hint,
            });
        }
    }

    if event == "PostToolUse"
        && tool == Some("Bash")
        && let Some(text) = bash_advice(env, meta, ws, input, now)
    {
        reply = Some(Reply {
            event: "PostToolUse",
            text,
        });
    }

    if named
        && !env.is_off(Nudge::Chain)
        && let Some(text) = chain_advice_for(event, tool, &meta.join("repl-chain"), ws, now)
    {
        reply = Some(Reply::append(reply, &text));
    }

    if event == "PostToolUse"
        && named
        && let Some(text) = zero_comments_advice(&env.root, meta, ws, input)
    {
        reply = Some(Reply::append(reply, &text));
    }

    reply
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

/// Record `input` for the workspace in `env` and return the advice the call earns, if any. Never fails: a status hook must not get in
/// the agent's way.
pub fn run(env: &Env, input: &Value, ports: &Ports<'_>, timer: &mut Timer) -> Option<Reply> {
    let ws = env.ws()?;
    let meta = env.meta();
    let event = str_field(input, "hook_event_name").unwrap_or("");
    let now = (ports.now)();

    timer.payload(Some(event), str_field(input, "tool_name"));

    if event == "PostToolUse" {
        drop(fs::remove_file(compact_marker(&meta, ws)));
    }

    timer.run("history", || history(env, &meta, ws, event, input, now));
    bookkeeping(env, &meta, ws, event, input, ports, timer);

    let reply = advice(env, &meta, ws, event, input, now);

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

    reply
}
