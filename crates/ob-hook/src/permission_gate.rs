//! `overbridge permission-gate`: Claude's `PermissionRequest` hook for a workspace agent.
//!
//! With `request.prompts` on, the prompt becomes a `permission` request in the @requests inbox and
//! the hook waits. Allowed: the call goes ahead once. Declined, or unanswered after
//! `request.prompt-timeout-seconds`: it is refused and the agent is told to carry on with other
//! work. Off, or when nothing can be stored, it prints nothing and Claude shows its own prompt. Tool input JSON is printed by serde, so `1.0` shows as `1.0`.

use std::path::Path;

use ob_request::{ARGV_ITEM_MAX, Kind, Limits, NewRequest, Record, Status, Store, random_id};
use serde_json::{Value, json};

use crate::env::Env;
use crate::origin;

/// Tools whose prompt is a question for the user: Claude shows these itself, as declining would stop the agent from asking or getting a plan approved.
const SELF_PROMPTING: [&str; 2] = ["AskUserQuestion", "ExitPlanMode"];

const POLL_MS: u64 = 500;

const DECLINED: &str = "The user declined this permission prompt. Do not retry it. Continue with other work that needs no permission, and note in your report what you skipped.";
const TIMEOUT: &str = "Nobody answered this permission prompt in time, so it was skipped (declined). Do not retry it. Continue with other work that needs no permission, and note in your report what you skipped.";
const TOO_LONG: &str = "This permission prompt was declined because the call is too long to show for approval. Do not retry it as it is. Split it into smaller calls, or continue with other work, and note in your report what you skipped.";

/// The root `request` settings the gate reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub prompts: bool,
    pub prompt_timeout_seconds: u64,
    pub limits: Limits,
}

impl Settings {
    /// Read the `request` block of the root layers' JSON.
    #[must_use]
    pub fn from_json(block: &Value) -> Self {
        let int =
            |key: &str, default: u64| block.get(key).and_then(Value::as_u64).unwrap_or(default);
        let flag =
            |key: &str, default: bool| block.get(key).and_then(Value::as_bool).unwrap_or(default);
        let prompt_timeout_seconds = int("promptTimeoutSeconds", 300);

        Self {
            enabled: flag("enabled", true),
            prompts: flag("prompts", false),
            prompt_timeout_seconds,
            limits: Limits {
                max_pending: usize::try_from(int("maxPending", 3)).unwrap_or(usize::MAX),
                expiry_ms: prompt_timeout_seconds.saturating_mul(1000),
                max_per_hour: usize::try_from(int("maxPerHour", 20)).unwrap_or(usize::MAX),
            },
        }
    }
}

/// How a prompt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Allowed,
    Declined,
    Timeout,
    /// The request vanished or no longer verifies.
    Gone,
    /// The call is too long to show for approval.
    TooLong,
}

/// What Claude's `PermissionRequest` hook reads from stdout.
#[must_use]
pub fn prompt_output(answer: Answer, note: Option<&str>) -> String {
    let decision = match answer {
        Answer::Allowed => json!({ "behavior": "allow" }),
        Answer::Declined => {
            let message = note.map_or_else(
                || DECLINED.to_owned(),
                |note| format!("{DECLINED} The user's note: {note}"),
            );

            json!({ "behavior": "deny", "message": message })
        }
        Answer::Timeout | Answer::Gone => json!({ "behavior": "deny", "message": TIMEOUT }),
        Answer::TooLong => json!({ "behavior": "deny", "message": TOO_LONG }),
    };

    json!({ "hookSpecificOutput": { "hookEventName": "PermissionRequest", "decision": decision } })
        .to_string()
}

fn clean(text: &str) -> String {
    text.replace('\0', "")
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

fn summary_of(input: &Value) -> String {
    let args = input
        .get("tool_input")
        .cloned()
        .unwrap_or_else(|| json!({}));

    clean(
        &args
            .get("command")
            .and_then(Value::as_str)
            .map_or_else(|| args.to_string(), str::to_owned),
    )
}

fn tool_of(input: &Value) -> String {
    clean(
        input
            .get("tool_name")
            .and_then(Value::as_str)
            .unwrap_or_default(),
    )
}

/// Whether the input is too long for the inbox: approving a cut-off summary would allow the unseen rest.
#[must_use]
pub fn too_long(input: &Value) -> bool {
    units(&summary_of(input)) > ARGV_ITEM_MAX || units(&tool_of(input)) > ARGV_ITEM_MAX
}

/// The inbox's argv: the tool name and a summary of its input (the command for Bash, else the input JSON).
#[must_use]
pub fn prompt_argv(input: &Value) -> Vec<String> {
    let tool = tool_of(input);
    let tool = tool.trim_start_matches('-').trim();

    vec![
        if tool.is_empty() {
            "unknown-tool".to_owned()
        } else {
            tool.to_owned()
        },
        summary_of(input),
    ]
}

/// The clock and the pause the wait runs on.
pub struct Ports<'run> {
    pub now: &'run dyn Fn() -> u64,
    pub sleep: &'run dyn Fn(u64),
}

impl std::fmt::Debug for Ports<'_> {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_struct("Ports").finish_non_exhaustive()
    }
}

/// Wait for a decision until the prompt expires. A request that vanished or no longer verifies is declined.
pub fn wait_for_answer(read: &dyn Fn() -> Option<Record>, ports: &Ports<'_>) -> Answer {
    loop {
        let Some(record) = read() else {
            return Answer::Gone;
        };

        match record.effective_status((ports.now)()) {
            Status::Done => return Answer::Allowed,
            Status::Pending => (ports.sleep)(POLL_MS),
            Status::Expired => return Answer::Timeout,
            Status::Running
            | Status::Failed
            | Status::Denied
            | Status::Refused
            | Status::Manual => return Answer::Declined,
        }
    }
}

/// The agent's own workspace; none for an orchestration tab or outside any workspace.
fn workspace_of(env: &Env, input: &Value) -> Option<String> {
    if let Some(name) = env.name.clone().filter(|name| !name.is_empty()) {
        return Some(name);
    }

    let dir = input
        .get("agent_cwd")
        .or_else(|| input.get("cwd"))
        .and_then(Value::as_str)?;
    let first = Path::new(dir)
        .strip_prefix(&env.root)
        .ok()?
        .components()
        .next()?
        .as_os_str()
        .to_str()?;

    (!first.starts_with('.')).then(|| first.to_owned())
}

/// Store `input` as a permission request, wait for the user's answer and give what the hook prints.
fn ask_user(
    env: &Env,
    settings: &Settings,
    input: &Value,
    ws: &str,
    ports: &Ports<'_>,
) -> Option<String> {
    let meta = env.meta();
    let origin = origin::read(&meta, ws);
    let taint = origin.as_ref().map_or_else(
        || vec!["no hook record of this turn, so it is treated as tainted".to_owned()],
        |origin| origin.taint.clone(),
    );
    let cwd = input
        .get("agent_cwd")
        .or_else(|| input.get("cwd"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| {
            std::env::current_dir()
                .ok()
                .map(|dir| dir.to_string_lossy().into_owned())
        })?;
    let store = Store::new(&meta);
    let new = NewRequest {
        argv: prompt_argv(input),
        cwd,
        ws: ws.to_owned(),
        session: origin.as_ref().and_then(|origin| origin.session.clone()),
        turn: origin.as_ref().map(|origin| origin.turn.clone()),
        why: String::new(),
        tainted: !taint.is_empty(),
        taint,
        timeout_ms: settings.prompt_timeout_seconds.saturating_mul(1000),
        manual: false,
        kind: Some(Kind::Permission),
    };
    let record = store
        .create(&new, &random_id().ok()?, &settings.limits, (ports.now)())
        .ok()?;
    let answer = wait_for_answer(&|| store.read(&record.id), ports);

    if answer == Answer::Timeout {
        store.audit("prompt-timeout", &record, (ports.now)());
    }

    let note = store.read(&record.id).and_then(|decided| decided.note);

    Some(prompt_output(answer, note.as_deref()))
}

/// What to print for `stdin`; nothing leaves Claude's own prompt in place, as does every failure.
#[must_use]
pub fn run_hook(env: &Env, settings: &Settings, stdin: &str, ports: &Ports<'_>) -> Option<String> {
    if !settings.enabled || !settings.prompts {
        return None;
    }

    let input: Value = serde_json::from_str(stdin).ok()?;
    let ws = workspace_of(env, &input)?;

    if input
        .get("tool_name")
        .and_then(Value::as_str)
        .is_some_and(|tool| SELF_PROMPTING.contains(&tool))
    {
        return None;
    }

    if too_long(&input) {
        return Some(prompt_output(Answer::TooLong, None));
    }

    ask_user(env, settings, &input, &ws, ports)
}
