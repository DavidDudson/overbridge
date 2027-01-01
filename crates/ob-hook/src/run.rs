//! Record one hook payload that `dispatch` routes here.

use std::fs;
use std::path::Path;

use ob_fs::SystemPace;
use ob_fs::inbox::Once;
use ob_inbox::Notice;
use serde_json::Value;

use crate::agent_gate;
use crate::approvals::approvals_advice;
use crate::asks::{self, Ask};
use crate::calls;
use crate::classify::is_check_command;
use crate::denial::failure_denial;
use crate::env::{Env, Nudge};
use crate::gh::{gh_writes, invalidate_paths};
use crate::history::{
    MAX_FILE_BYTES, append_trim, claude_record, enrich, is_not_found_error, store_file,
};
use crate::lsp_diagnostics::{DaemonHost, diagnostics_advice, is_code_edit, judge_check};
use crate::lsp_nudge::lsp_advice;
use crate::lsp_rules::{Tuning, opted_in};
use crate::missing_path::{RealFs, missing_read, scope_for};
use crate::poll_nudge::poll_advice_for;
use crate::prompt::{Typed, clear_seen, goal_of, record_human_input, record_watch_turn};
use crate::read_nudge::{FileStore, cd_advice, read_advice_for};
use crate::refresh::claim;
use crate::repl_chain::chain_advice_for;
use crate::sandbox;
use crate::session::{
    clear_backgrounds, clear_subagent, clear_subagents, continuing_end, mark_background,
    mark_compact, mark_subagent, owed_turn, pause_subagents, resume_subagent, subagent_record,
    take_background,
};
use crate::state::{
    Activity, Goal, State, activity_action, next_state, open_question, read_state, record_state,
    set_action, subagent_ids, waiting_tool,
};
use crate::stop::{
    ASK_HELD_NOTE, ASK_TOOL_REASON, ASK_TOOL_SHIP_REASON, COMPACT_RESTART_REASON, asked_in_text,
    take_compact_restart, transcript_records,
};
use crate::timing::{self, Timer};
use crate::unanswered;
use crate::util::str_field;
use crate::{edits, hold, inbox, origin, schedule, tooling, turn};
use ob_shellview::{output_size, shell_view};

/// One hook call: who it is for and what arrived.
#[derive(Clone, Copy)]
struct Hook<'a> {
    env: &'a Env,
    meta: &'a Path,
    ws: &'a str,
    event: &'a str,
    input: &'a Value,
    now: u64,
}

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
    /// The pids of the session's background shells.
    pub background: &'a dyn Fn() -> Vec<u32>,
    /// `POST /lsp/diagnostics` to the server with this body and a limit of this many milliseconds past it; the answer's text on a 200.
    pub diagnostics: &'a dyn Fn(&str, u64) -> Option<String>,
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Ports").finish_non_exhaustive()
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
    /// `additionalContext`, or the `reason` of a block.
    pub text: String,
    /// A `Stop` the hook blocks: the agent goes on instead of ending its turn.
    pub block: bool,
}

impl Reply {
    /// The reply as compact JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        if self.block {
            return format!(
                r#"{{"decision":"block","reason":{}}}"#,
                Value::from(self.text.as_str())
            );
        }

        format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":{},"additionalContext":{}}}}}"#,
            Value::from(self.event),
            Value::from(self.text.as_str())
        )
    }

    /// Add `text` on a new line; the event becomes `PostToolUse`.
    fn append(reply: Option<Self>, text: &str) -> Self {
        Self {
            event: "PostToolUse",
            text: reply.map_or_else(
                || text.to_owned(),
                |response| format!("{}\n{text}", response.text),
            ),
            block: false,
        }
    }

    fn blocking(reason: &str) -> Self {
        Self {
            event: "Stop",
            text: reason.to_owned(),
            block: true,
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

fn history(call: &Hook<'_>) {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        now,
        ..
    } = *call;

    if env.name.is_some() {
        let ask = Ask {
            meta,
            ws,
            at: now,
            keep: env.human_text,
        };

        drop(asks::record(&ask, event, input));
    }

    if let Some(mut record) = claude_record(input, now) {
        enrich(
            &mut record,
            input,
            &|| scope(env, ws, input),
            crate::providers::PROVIDERS.vocabulary(),
        );
        drop(append_trim(
            &store_file(meta, "history", ws),
            &Value::Object(record),
            MAX_FILE_BYTES,
        ));
    }

    if event == "Stop"
        && let Some(transcript) =
            str_field(input, "transcript_path").filter(|transcript| !transcript.is_empty())
    {
        for record in transcript_records(meta, ws, transcript, now, env.home.to_str()) {
            drop(append_trim(
                &store_file(meta, "history", ws),
                &record,
                MAX_FILE_BYTES,
            ));
        }
    }

    // a blocked `Stop` never gets here, so each turn is read once
    if matches!(event, "Stop" | "StopFailure" | "Interrupt") {
        schedule::record_firing(&env.root, meta, ws, input);
    }

    if event == "SubagentStop"
        && let (Some(id), Some(path)) = (
            str_field(input, "agent_id").filter(|agent| !agent.is_empty()),
            str_field(input, "agent_transcript_path").filter(|path| !path.is_empty()),
        )
        && let Some(record) = subagent_record(path, id, str_field(input, "agent_type"), now)
    {
        drop(append_trim(
            &store_file(meta, "history", ws),
            &record,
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

    let stdout = match input
        .get("tool_response")
        .and_then(|response| response.get("stdout"))
    {
        None | Some(Value::Null) => "",
        Some(Value::String(text)) => text.as_str(),
        Some(_) => return None,
    };
    let store = FileStore {
        file: meta.join("read-nudge").join(format!("{ws}.json")),
        now: &move || now,
    };
    let read = (!env.is_off(Nudge::Read))
        .then(|| {
            read_advice_for(
                &view,
                stdout,
                &store,
                crate::providers::PROVIDERS.vocabulary(),
            )
        })
        .flatten();
    let parts: Vec<String> = [cd(), read].into_iter().flatten().collect();

    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// A check that was queued (75), timed out (124) or stalled (137) gave no verdict on the code.
fn unfinished_check(input: &Value) -> bool {
    str_field(input, "error").is_some_and(|text| {
        ["Exit code 75", "Exit code 124", "Exit code 137"]
            .iter()
            .any(|code| text.starts_with(code))
    })
}

/// The language-server rules' advice for a finished call: the nudges and the post-edit diagnostics. A finished `overbridge check`
/// also judges the diagnostics shown before it.
fn lsp_replies(call: &Hook<'_>, (timer, ports): (&mut Timer, &Ports<'_>)) -> Option<String> {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        now,
        ..
    } = *call;

    if !env.lsp_nudge
        || !opted_in(meta, ws)
        || event != "PostToolUse" && event != "PostToolUseFailure"
    {
        return None;
    }

    let command = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command");

    if command.is_some_and(is_check_command) && !unfinished_check(input) {
        judge_check(meta, ws, event == "PostToolUse", now);
    }
    if event != "PostToolUse" {
        return None;
    }

    let lines: Vec<String> = [
        lsp_advice(
            input,
            &meta.join("lsp-nudge").join(format!("{ws}.json")),
            &store_file(meta, "lsp-rules", ws),
            now,
            Tuning::default(),
        ),
        is_code_edit(input)
            .then(|| {
                timer.run("lsp-diagnostics", || {
                    diagnostics_advice(input, meta, ws, now, &DaemonHost(ports.diagnostics))
                })
            })
            .flatten(),
    ]
    .into_iter()
    .flatten()
    .collect();

    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Every piece of advice a call earns, in output order.
fn advice(call: &Hook<'_>, (timer, ports): (&mut Timer, &Ports<'_>)) -> Option<Reply> {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        now,
        ..
    } = *call;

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
                block: false,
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
            block: false,
        });
    }

    if let Some(text) = lsp_replies(call, (timer, ports)) {
        reply = Some(Reply::append(reply, &text));
    }

    if named
        && !env.is_off(Nudge::Chain)
        && let Some(text) = chain_advice_for(event, tool, &meta.join("repl-chain"), ws, now)
    {
        reply = Some(Reply::append(reply, &text));
    }

    if named
        && !env.is_off(Nudge::Poll)
        && let Some(text) = poll_advice_for(
            event,
            tool,
            output_size(input.get("tool_response")).map(|size| size.out),
            &meta.join("poll-nudge").join(format!("{ws}.json")),
            now,
        )
    {
        reply = Some(Reply::append(reply, &text));
    }

    if event == "PostToolUse"
        && named
        && let Some(text) = approvals_advice(&env.root, meta, ws, input)
    {
        reply = Some(Reply::append(reply, &text));
    }

    if named && unanswered::timed_out(event, input) {
        reply = Some(Reply::append(reply, unanswered::TIMED_OUT));
    }

    reply
}

fn bookkeeping(call: &Hook<'_>, ports: &Ports<'_>, timer: &mut Timer) {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        ..
    } = *call;

    let tool = str_field(input, "tool_name");
    let command = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command");
    let id = str_field(input, "tool_use_id").unwrap_or("");
    let named = env.name.is_some();

    if tool == Some("Bash") {
        track_bash_call(meta, ws, event, command, id);
    }

    match event {
        "UserPromptSubmit" | "Stop" | "StopFailure" | "SessionEnd" | "Interrupt" => {
            tooling::clear_all(meta, ws);
        }
        "PermissionDenied" => tooling::clear(meta, ws, id),
        "PostToolBatch" => {
            for refused in calls::batch_ids(input) {
                tooling::clear(meta, ws, refused);
            }
        }
        _ => {}
    }

    let received = turn::Event {
        name: event,
        tool,
        source: str_field(input, "source"),
    };

    drop(turn::record(meta, ws, &received, (ports.now)()));

    match event {
        "UserPromptSubmit" => prompt_bookkeeping(call, ports, timer),
        "Stop" => close_turn(env, meta, ws, (timer, ports)),
        "PostToolUse" => post_tool_bookkeeping(env, meta, ws, input, (timer, ports)),
        _ => {}
    }

    if named && matches!(event, "SessionStart" | "UserPromptSubmit" | "PostToolUse") {
        drop(origin::record(meta, ws, event, input, (ports.now)()));
    }

    track_subagents(meta, ws, event, input);
}

/// Marks a Bash call that is not a check as running, and clears the mark when it ends.
fn track_bash_call(meta: &Path, ws: &str, event: &str, command: Option<&str>, id: &str) {
    if event == "PreToolUse" && command.is_some_and(|text| !is_check_command(text)) {
        drop(tooling::mark(meta, ws, id));
    } else if matches!(event, "PostToolUse" | "PostToolUseFailure") {
        tooling::clear(meta, ws, id);
    }
}

/// Closes the turn's snapshot when the agent stops.
fn close_turn(env: &Env, meta: &Path, ws: &str, (timer, ports): (&mut Timer, &Ports<'_>)) {
    timer.run("snapshot", || {
        drop(ob_turn::snapshot::close_turn(
            meta,
            &env.root.join(ws),
            ws,
            &ob_turn::snapshot::Options::from_env(),
        ));
    });
    timer.run("turn-category", || record_category(meta, ws, (ports.now)()));
}

/// Keeps the ended turn's category in history, where checks are grouped by it.
fn record_category(meta: &Path, ws: &str, now: u64) {
    let history = store_file(meta, "history", ws);

    if let Some(line) = ob_turn::closed::turn_record(meta, ws, &history, now) {
        drop(append_trim(&history, &line, MAX_FILE_BYTES));
    }
}

/// What a finished tool call records: the edit it made, and the server cache a `gh` write invalidates.
fn post_tool_bookkeeping(
    env: &Env,
    meta: &Path,
    ws: &str,
    input: &Value,
    (timer, ports): (&mut Timer, &Ports<'_>),
) {
    if env.name.is_some() {
        drop(edits::record(&env.root, meta, ws, input));
    }

    schedule::record_call(&env.root, meta, ws, input);

    let command = str_field(input.get("tool_input").unwrap_or(&Value::Null), "command");

    if str_field(input, "tool_name") == Some("Bash")
        && let (Some(command), Some(name)) = (command, env.name.as_deref())
        && let Some(write) = gh_writes(command, crate::providers::PROVIDERS.vocabulary())
    {
        timer.run("server", || {
            for path in invalidate_paths(name, &write) {
                (ports.post)(&path);
            }
        });
    }
}

/// Marks and clears the subagents the event starts and stops.
fn track_subagents(meta: &Path, ws: &str, event: &str, input: &Value) {
    let source = str_field(input, "source");
    let agent = str_field(input, "agent_id").filter(|agent| !agent.is_empty());

    match (event, agent) {
        ("SubagentStart", Some(id)) => {
            let agent_type = str_field(input, "agent_type").unwrap_or("");

            // the marker goes first, so the start never counts zero times
            if mark_subagent(meta, ws, id, agent_type).is_ok() {
                agent_gate::release_start(meta, ws, agent_type);
            }
        }
        ("SubagentStop", Some(id)) => {
            clear_subagent(meta, ws, id);
            report_background(meta, ws, id);
        }
        ("PostToolUse", None) => launched_background(meta, ws, input),
        ("PreToolUse", Some(id)) => resume_subagent(meta, ws, id),
        ("Interrupt" | "StopFailure", _) => pause_subagents(meta, ws),
        ("SessionStart", _) if source != Some("compact") => {
            clear_subagents(meta, ws);

            if source != Some("resume") {
                clear_backgrounds(meta, ws);
            }
        }
        ("SessionEnd", _) if !continuing_end(str_field(input, "reason")) => {
            clear_subagents(meta, ws);
            clear_backgrounds(meta, ws);
        }
        _ => {}
    }

    if let Some(id) = calls::stopped_agent(event, input) {
        clear_subagent(meta, ws, id);
        drop(take_background(meta, ws, id));
    }
}

fn launched_background(meta: &Path, ws: &str, input: &Value) {
    let Some(response) = input
        .get("tool_response")
        .filter(|response| str_field(response, "status") == Some("async_launched"))
    else {
        return;
    };

    if let Some(id) = str_field(response, "agentId").filter(|id| !id.is_empty()) {
        let description = str_field(response, "description").unwrap_or("");

        drop(mark_background(meta, ws, id, description));
    }
}

fn report_background(meta: &Path, ws: &str, id: &str) {
    const CATEGORY: &str = "agent-done";

    let Some(priority) = ob_fs::inbox::priority_of(CATEGORY) else {
        return;
    };
    let Some(description) = take_background(meta, ws, id) else {
        return;
    };
    let once = Once {
        id: &format!("{CATEGORY}:{id}"),
        category: CATEGORY,
        priority,
        summary: &format!("background agent finished: {description}"),
        body: "",
        sender: ob_inbox::Sender::Agent.key(),
    };

    let _stored = ob_inbox::push_once(meta, ws, &once, &SystemPace);
}

/// A held question that closed unanswered is recorded as such. Those open when a session starts went with the old session,
/// so the new one is woken to ask them again.
fn close_questions(call: &Hook<'_>) {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        now,
    } = *call;
    let restarted =
        event == "SessionStart" && matches!(str_field(input, "source"), Some("startup" | "resume"));
    let closed = unanswered::closed_unanswered(event, input)
        .then(|| unanswered::closed_id(input))
        .flatten();

    if !restarted && closed.is_none() {
        return;
    }

    let ask = Ask {
        meta,
        ws,
        at: now,
        keep: env.human_text,
    };
    drop(asks::close_open(&ask, closed, |questions| {
        if !restarted {
            return true;
        }

        drop(ob_guard::unanswered::set(meta, ws));

        let wording = match questions.as_slice() {
            [] => "its wording was not stored, so take it from your transcript".to_owned(),
            _ => Value::from(questions).to_string(),
        };
        let body = format!(
            "A question was open when your last session ended, and the user has not answered it. Ask it again with AskUserQuestion before anything that depends on it: {wording}"
        );

        ob_inbox::push(meta, ws, Notice::Info, &body, &SystemPace)
    }));
}

/// What a prompt starts: the turn's start trees, the approval-nudge memory, the watch marker and the typed text.
fn prompt_bookkeeping(call: &Hook<'_>, ports: &Ports<'_>, timer: &mut Timer) {
    let Hook {
        env,
        meta,
        ws,
        input,
        ..
    } = *call;

    let prompt = str_field(input, "prompt");
    let now = (ports.now)();
    let named = env.name.is_some();

    timer.run("snapshot", || {
        drop(ob_turn::snapshot::record(
            meta,
            &env.root.join(ws),
            ws,
            (i64::try_from(now).unwrap_or(i64::MAX), prompt),
            &ob_turn::snapshot::Options::from_env(),
        ));
    });
    ob_fs::inbox::claim_turn(meta, ws, &SystemPace);

    if named {
        clear_seen(meta, ws);
        drop(record_watch_turn(meta, ws, prompt));
    }

    // what the person typed, for the Stats tab
    if named {
        timer.run("human", || {
            drop(record_human_input(
                meta,
                ws,
                &Typed {
                    prompt,
                    session: str_field(input, "session_id"),
                    at: now,
                    keep: env.human_text,
                },
            ));
        });
    }
}

/// Keeps the card waiting on a held question, whatever the turn did meanwhile; whether it did.
fn keep_held_question(meta: &Path, ws: &str, event: &str, now: u64) -> bool {
    let held = matches!(event, "Stop" | "Interrupt") && unanswered::on_screen(meta, ws);

    if held {
        drop(record_state(
            meta,
            ws,
            State::Waiting,
            now,
            &Activity {
                tool: Some("AskUserQuestion"),
                ..Activity::default()
            },
        ));
    }

    held
}

/// The recorded state the next one depends on. An interrupt resets an open question only, never another prompt.
fn current_state(meta: &Path, ws: &str, event: &str, now: u64) -> Option<State> {
    match event {
        "Notification" | "PreToolUse" => read_state(meta, ws, now),
        "Interrupt" => open_question(meta, ws, now).map(|_| State::Waiting),
        _ => None,
    }
}

fn state(call: &Hook<'_>, (timer, ports): (&mut Timer, &Ports<'_>)) {
    let Hook {
        meta,
        ws,
        event,
        input,
        now,
        ..
    } = *call;

    // held until the card is written, so a parallel call's hook cannot write an older action over a newer one
    let _lock = calls::lock(meta, ws);

    calls::record(meta, ws, event, input, now);

    if keep_held_question(meta, ws, event, now) {
        return;
    }

    let shown = calls::shown(meta, ws, &subagent_ids(meta, ws, now), now);
    let current = current_state(meta, ws, event, now);
    let Some(next) = next_state(event, input, current) else {
        if matches!(
            event,
            "SubagentStart"
                | "SubagentStop"
                | "PermissionDenied"
                | "PostToolBatch"
                | "Interrupt"
                | "StopFailure"
        ) {
            drop(set_action(meta, ws, shown));
        }

        return;
    };
    let asked = if matches!(
        event,
        "Notification" | "PermissionRequest" | "PostToolUse" | "PostToolUseFailure"
    ) {
        open_question(meta, ws, now)
    } else {
        None
    };

    // another call ending (the script that asked, a subagent's) does not answer the question
    if event != "Notification"
        && asked
            .as_deref()
            .is_some_and(|tool| input.get("tool_name").and_then(Value::as_str) != Some(tool))
    {
        return;
    }

    let tool = if next == State::Waiting {
        asked.or_else(|| waiting_tool(input))
    } else {
        None
    };
    let action = activity_action(event, shown);
    let goal = (event == "UserPromptSubmit").then(|| {
        goal_of(str_field(input, "prompt")).map_or(Goal::Clear, |goal| Goal::Set(goal.to_owned()))
    });

    let bg = if next == State::Done {
        timer.run("background", || (ports.background)())
    } else {
        Vec::new()
    };

    timer.run("state", || {
        drop(record_state(
            meta,
            ws,
            next,
            now,
            &Activity {
                goal: goal.as_ref(),
                action: action.as_ref(),
                bg: &bg,
                end_reason: (next == State::End)
                    .then(|| str_field(input, "reason"))
                    .flatten(),
                tool: tool.as_deref(),
            },
        ));
    });
}

/// Takes back the open call of a `PreToolUse` the guard refused: no event ends it.
pub(crate) fn drop_refused(env: &Env, input: &Value, now: u64) {
    let Some(ws) = env.ws() else {
        return;
    };
    let meta = env.meta();
    let _lock = calls::lock(&meta, ws);

    if env.name.is_some() {
        let ask = Ask {
            meta: &meta,
            ws,
            at: now,
            keep: env.human_text,
        };

        drop(asks::record(&ask, "Refused", input));
    }

    calls::forget(&meta, ws, input);
    drop(set_action(
        &meta,
        ws,
        calls::shown(&meta, ws, &subagent_ids(&meta, ws, now), now),
    ));
}

fn stop_hook_active(input: &Value) -> bool {
    input.get("stop_hook_active").and_then(Value::as_bool) == Some(true)
}

/// A `Stop` the hook sends back: right after an automatic compaction, after a turn that ended on a plain-text question, or while
/// tasks are open. The agent is busy again, so nothing else is recorded.
fn stop_block(call: &Hook<'_>, ports: &Ports<'_>) -> Option<Reply> {
    let Hook {
        env,
        meta,
        ws,
        event,
        input,
        now,
        ..
    } = *call;

    // the turn that asked ends while the dialog stays open, which is no reason to send it back
    if event != "Stop" || unanswered::on_screen(meta, ws) {
        return None;
    }

    let first = !stop_hook_active(input);

    if first {
        hold::reset(meta, ws);
    }

    let asked = env.name.as_ref().and_then(|_| {
        str_field(input, "transcript_path")
            .filter(|path| !path.is_empty())
            .and_then(asked_in_text)
    });

    // an offer to ship assumes nothing: the agent is told to ship or mark it
    let marked = asked
        .as_deref()
        .is_some_and(|text| !ob_guard::ship_ask::offers_ship(text));

    if marked {
        drop(ob_guard::unanswered::set(meta, ws));
    }

    let reason = if first && take_compact_restart(meta, ws, now) {
        COMPACT_RESTART_REASON.to_owned()
    } else if first && asked.is_some() {
        let name = env.name.as_deref();
        let review = name.is_none_or(|name| {
            ob_guard::ship_ask::needs_review(
                &env.root,
                meta,
                name,
                crate::providers::PROVIDERS.vocabulary(),
            )
        });
        let fault = name
            .and_then(|name| ob_guard::ship_ask::claimed(meta, name).err())
            .map_or_default(|fault| format!(" {fault}"));

        let reason = if review {
            ASK_TOOL_REASON
        } else {
            ASK_TOOL_SHIP_REASON
        };
        let held = if marked { ASK_HELD_NOTE } else { "" };

        format!("{reason}{held}{fault}")
    } else {
        env.name.as_ref()?;
        hold::take(&hold::Stop {
            meta,
            root: &env.root,
            off: env.is_off(Nudge::TaskHold),
            ws,
            input,
            now,
            background: ports.background,
        })?
    };

    drop(record_state(
        meta,
        ws,
        State::Busy,
        now,
        &Activity::default(),
    ));

    Some(Reply::blocking(&reason))
}

/// Record `input` for the workspace in `env` and return the advice the call earns, if any. Never fails: a status hook must not get in
/// the agent's way.
pub fn run(env: &Env, input: &Value, ports: &Ports<'_>, timer: &mut Timer) -> Option<Reply> {
    let ws = env.ws()?;
    let meta = env.meta();
    let event = str_field(input, "hook_event_name").unwrap_or("");
    let now = (ports.now)();
    let call = Hook {
        env,
        meta: &meta,
        ws,
        event,
        input,
        now,
    };

    timer.payload(Some(event), str_field(input, "tool_name"));

    // before anything below resets the turn receipt, the card or the call markers
    owed_turn(&meta, ws, event, input);

    if event == "PreCompact" && str_field(input, "trigger") == Some("auto") {
        drop(mark_compact(&meta, ws, now));
    } else if matches!(event, "UserPromptSubmit" | "PostToolUse") {
        drop(fs::remove_file(compact_marker(&meta, ws)));
    }

    if let Some(reply) = timer.run("hold", || stop_block(&call, ports)) {
        if env.timing {
            timing::append(&meta, ws, &timer.finish((ports.now)()));
        }

        return Some(reply);
    }

    timer.run("history", || history(&call));

    if event == "PreToolUse"
        && env.name.is_some()
        && let Some(cfg) = sandbox::section(&env.root)
    {
        timer.run("sandbox", || {
            sandbox::record(&cfg, env, input, now);
        });
    }

    bookkeeping(&call, ports, timer);

    if env.name.is_some() {
        drop(unanswered::record(&meta, ws, event, input));
        close_questions(&call);
    }

    let reply = advice(&call, (timer, ports));

    state(&call, (timer, ports));
    timer.run("login", || login(&call));

    if let Some(name) = env.name.as_deref()
        && claim(&meta, name, (ports.now)())
        && !timer.run("refresh", || (ports.notify_refresh)(name))
    {
        (ports.spawn_refresh)(name);
    }

    let reply = timer.run("inbox", || with_inbox(reply, &call));

    if env.timing {
        timing::append(&meta, ws, &timer.finish((ports.now)()));
    }

    reply
}

/// Start a login outage on an authentication failure, and end it on the first sign a login works.
fn login(call: &Hook<'_>) {
    let Hook {
        meta,
        ws,
        event,
        input,
        ..
    } = *call;
    let works = match event {
        "StopFailure" => {
            if str_field(input, "error") == Some("authentication_failed") {
                drop(ob_fs::login::report(meta, ws));
                // the waiter that woke this turn has exited: without its file the watch restarts the session
                if !inbox::held(meta, ws, &ob_fs::liveness::pid_alive) {
                    drop(fs::remove_file(ob_fs::inbox::waiter_path(meta, ws)));
                }
            }
            false
        }
        "Notification" => str_field(input, "notification_type") == Some("auth_success"),
        "SessionEnd" if !continuing_end(str_field(input, "reason")) => {
            ob_fs::login::forget(meta, ws);
            false
        }
        // only an agent that had failed proves it: another's turn may have run on the old token
        "Stop" => ob_fs::login::waiting(meta).iter().any(|name| name == ws),
        _ => false,
    };

    if works {
        ob_fs::login::recover(meta, ob_inbox::Sender::Watch.key(), &SystemPace);
    }
}

/// `reply` with the unread inbox events after it.
fn with_inbox(reply: Option<Reply>, call: &Hook<'_>) -> Option<Reply> {
    let advice = reply.as_ref().map_or(0, |found| found.text.chars().count());
    let Some(events) = inbox::context(call.env, call.input, advice, &SystemPace, call.now) else {
        return reply;
    };
    let event = match call.event {
        "UserPromptSubmit" => "UserPromptSubmit",
        "SessionStart" => "SessionStart",
        _ => "PostToolUse",
    };

    Some(Reply {
        event,
        text: reply.map_or_else(
            || events.clone(),
            |found| format!("{}\n{events}", found.text),
        ),
        block: false,
    })
}
