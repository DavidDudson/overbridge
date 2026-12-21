//! agy hook payloads in the shape the guard and the recorder read, as `src/agy-hook.ts` translates them: `from_agy` and `tool_decision`.
//!
//! The translation is best effort by design: a shell or file tool whose command or path cannot be found is an unreadable call (denied), an unknown tool
//! has every path it names checked as a write, and a script's paths are found by pattern. Golden: `proto/fixtures/agy/cases.json`, recorded from the
//! TypeScript by a one-off recorder (deleted with the TypeScript) and replayed by `tests/agy.rs`.

use std::sync::LazyLock;

use ob_shellview::js::{group, re};
use regress::Regex;
use serde_json::{Map, Value, json};

use crate::util::{str_field, test};

/// The guard's tool name for an agy call it cannot read safely; the guard denies it with `tool_input.reason`.
pub const UNREADABLE_TOOL: &str = "AgyUnreadable";

/// The message of the deny that keeps agy out of the `.agents` folder overbridge manages.
pub const AGENTS_MANAGED: &str = "workspace .agents config is managed by overbridge";

const SHELL_TOOL: &str = "run_command";

/// agy's tool that runs a script; the guard checks every string in the call as a shell command.
const SCRIPT_TOOL: &str = "run_workflow";

/// agy tools that change a file, by the Claude tool the guard checks them as.
const WRITE_TOOLS: [(&str, &str); 5] = [
    ("write_file", "Write"),
    ("edit_file", "Edit"),
    ("write_to_file", "Write"),
    ("replace_file_content", "Edit"),
    ("multi_replace_file_content", "MultiEdit"),
];

/// agy tools that read files or folders, by the Claude tool the guard checks them as.
const READ_TOOLS: [(&str, &str); 6] = [
    ("read_file", "Read"),
    ("view_file", "Read"),
    ("view_file_outline", "Read"),
    ("list_dir", "LS"),
    ("grep_search", "Grep"),
    ("find_by_name", "Glob"),
];

/// agy tools that name no file and run no command, so the guard has nothing to check.
const NO_PATH_TOOLS: [&str; 7] = [
    "search_web",
    "read_url_content",
    "command_status",
    "read_terminal",
    "ask_question",
    "manage_task",
    "manage_subagents",
];

/// Argument names that hold free text, which can start with `/` without naming a path.
static FREE_TEXT_ARG: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"^(?:message|prompt|systemprompt|instructions|description|summary|toolsummary|title|query)$",
        "i",
    )
});

/// A path anywhere in a script, after any character that cannot end a word.
static SCRIPT_PATH: LazyLock<Regex> =
    LazyLock::new(|| re(r#"(?<![\w.-])(?:~|\.\.|\/)[^\s'"`;|&()<>,+[\]{}]*"#, "g"));

/// A string literal in a script: single-quoted, double-quoted or a template literal.
static SCRIPT_LITERAL: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r#"'((?:[^'\\\n]|\\.)*)'|"((?:[^"\\\n]|\\.)*)"|`((?:[^`\\]|\\.)*)`"#,
        "g",
    )
});

/// A script that names the workspace's `.agents` folder.
static AGENTS_DIR: LazyLock<Regex> = LazyLock::new(|| re(r"(?<![\w-])\.agents\b", ""));

/// Argument names agy tools give a file or folder in, in any case.
static PATH_ARG: LazyLock<Regex> =
    LazyLock::new(|| re(r"(?:path|file|directory|dir|uri|workspace)s?$", "i"));

/// A one-line string value that reads as a path whatever its key: absolute, home-relative, or holding a `..` segment.
static PATH_VALUE: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(?:~|\/|file:\/\/|[^\n]*(?:^|\/)\.\.(?:\/|$))[^\n]*$", ""));

/// How hard `tool_paths` looks: by key only (a known tool, whose content arguments may start with `/`), or by key and by value (an unknown tool).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scan {
    Keys,
    KeysAndValues,
}

/// The guard's tool call: a Claude tool name, its input, and the folder a command runs in when agy gave one.
struct ToolCall {
    name: String,
    input: Value,
    cwd: Option<String>,
}

/// `file://` URI as the path the guard checks.
fn as_path(value: &str) -> String {
    value.strip_prefix("file://").unwrap_or(value).to_owned()
}

/// Every path an agy tool call names, through arrays and nested objects: values under a path-like key, and with `KeysAndValues` any one-line value outside free text that reads as a path.
fn tool_paths(args: &Value, scan: Scan, key: &str) -> Vec<String> {
    match args {
        Value::String(text) => {
            let by_value = scan == Scan::KeysAndValues
                && !test(&FREE_TEXT_ARG, key)
                && test(&PATH_VALUE, text);

            if !text.is_empty() && (test(&PATH_ARG, key) || by_value) {
                vec![as_path(text)]
            } else {
                Vec::new()
            }
        }
        Value::Array(items) => items
            .iter()
            .flat_map(|value| tool_paths(value, scan, key))
            .collect(),
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(key, value)| tool_paths(value, scan, key))
            .collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) => Vec::new(),
    }
}

/// Every string in an agy argument tree, keys excluded.
fn strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(items) => items.iter().flat_map(strings).collect(),
        Value::Object(fields) => fields.values().flat_map(strings).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) => Vec::new(),
    }
}

/// `dir` as an absolute path, a relative one taken from the hook's `cwd`.
fn under_cwd(base: Option<&str>, dir: &str) -> String {
    match base.filter(|base_dir| !base_dir.is_empty()) {
        Some(base_dir) if !(dir.starts_with('/') || dir.starts_with('~')) => {
            format!("{base_dir}/{dir}")
        }
        _ => dir.to_owned(),
    }
}

fn unreadable(name: &str, reason: &str) -> ToolCall {
    ToolCall {
        name: UNREADABLE_TOOL.to_owned(),
        input: json!({ "agy_tool": name, "reason": reason }),
        cwd: None,
    }
}

/// A shell command for the guard, in `given` (agy's `Cwd`, taken from the hook's `cwd` when relative) when there is one.
fn bash_call(
    command: &str,
    given: Option<&str>,
    base: Option<&str>,
    extra: Option<Vec<String>>,
) -> ToolCall {
    let mut input = Map::new();

    input.insert("command".into(), command.into());

    if let Some(literals) = extra {
        input.insert("commands".into(), literals.into());
    }

    ToolCall {
        name: "Bash".to_owned(),
        input: Value::Object(input),
        cwd: given
            .filter(|given| !given.is_empty())
            .map(|given| under_cwd(base, given)),
    }
}

/// `run_workflow` as a shell command over every string in the call, each path a script names on a line of its own, and each string literal as a command of its own.
fn script_call(name: &str, args: &Value, base: Option<&str>) -> ToolCall {
    let named = |key| str_field(args, key).is_some_and(|text| !text.is_empty());

    if !named("Script") && !named("ScriptPath") {
        return unreadable(
            name,
            &format!(
                "agy's {name} call has no Script or ScriptPath, so overbridge cannot check it"
            ),
        );
    }

    let scanned: Value = args.as_object().map_or(Value::Null, |object| {
        Value::Object(
            object
                .iter()
                .filter(|(key, _)| key.as_str() != "Cwd")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    });
    let text = strings(&scanned);

    if text.iter().any(|entry| test(&AGENTS_DIR, entry)) {
        return unreadable(name, AGENTS_MANAGED);
    }

    let found = text.iter().flat_map(|entry| {
        SCRIPT_PATH
            .find_iter(entry)
            .filter_map(|found| entry.get(found.range()).map(str::to_owned))
    });
    let literals: Vec<String> = text
        .iter()
        .flat_map(|entry| {
            SCRIPT_LITERAL.find_iter(entry).map(|found| {
                (1..=3)
                    .find_map(|group_index| group(&found, entry, group_index))
                    .unwrap_or_default()
                    .to_owned()
            })
        })
        .collect();
    let command = text
        .iter()
        .map(|text| (*text).to_owned())
        .chain(found)
        .collect::<Vec<_>>()
        .join("\n");

    bash_call(
        &command,
        str_field(args, "Cwd"),
        base,
        (!literals.is_empty()).then_some(literals),
    )
}

/// agy's tool call as the Claude tool the guard knows. A shell or file tool whose command or path is not where overbridge expects it is unreadable (denied).
fn claude_tool(name: &str, args: &Value, base: Option<&str>) -> ToolCall {
    if name == SHELL_TOOL {
        return str_field(args, "CommandLine")
            .filter(|dir| !dir.is_empty())
            .map_or_else(
                || {
                    unreadable(
                        name,
                        &format!(
                            "agy's {name} call has no CommandLine, so overbridge cannot check it"
                        ),
                    )
                },
                |command| bash_call(command, str_field(args, "Cwd"), base, None),
            );
    }

    if name == SCRIPT_TOOL {
        return script_call(name, args, base);
    }

    let known = WRITE_TOOLS
        .iter()
        .chain(READ_TOOLS.iter())
        .find(|(agy, _)| *agy == name)
        .map(|(_, claude)| *claude);
    let paths = tool_paths(
        args,
        if known.is_some() {
            Scan::Keys
        } else {
            Scan::KeysAndValues
        },
        "",
    );

    if let Some(tool) = known {
        return if paths.is_empty() {
            unreadable(
                name,
                &format!(
                    "agy's {name} call names no path overbridge can find, so it cannot check it"
                ),
            )
        } else {
            ToolCall {
                name: tool.to_owned(),
                input: json!({ "paths": paths }),
                cwd: None,
            }
        };
    }

    if NO_PATH_TOOLS.contains(&name) {
        return ToolCall {
            name: name.to_owned(),
            input: args.clone(),
            cwd: None,
        };
    }

    ToolCall {
        name: "Write".to_owned(),
        input: json!({ "paths": paths, "agy_tool": name }),
        cwd: None,
    }
}

/// Claude's name for an agy hook event; `PreInvocation` runs per model call, so only the first of a turn is a prompt.
fn claude_event(event: &str, raw: &Value) -> Option<&'static str> {
    match event {
        "SessionStart" => Some("SessionStart"),
        "PreToolUse" => Some("PreToolUse"),
        "Stop" => Some("Stop"),
        "PostToolUse" => Some(
            if raw
                .get("error")
                .is_some_and(|value| !value.is_null() && value.as_str() != Some(""))
            {
                "PostToolUseFailure"
            } else {
                "PostToolUse"
            },
        ),
        // a missing count is not a new prompt: PreInvocation runs on every model call
        "PreInvocation" => raw
            .get("invocationNum")
            .and_then(Value::as_f64)
            .filter(|ratio| *ratio <= 1.0)
            .map(|_| "UserPromptSubmit"),
        _ => None,
    }
}

/// An agy hook payload in Claude's shape; an event overbridge does not track has no `hook_event_name`.
#[must_use]
pub fn from_agy(raw: &Value) -> Value {
    let mut out = Map::new();

    if !raw.is_object() {
        return Value::Object(out);
    }

    let non_empty = |key: &str| str_field(raw, key).filter(|text| !text.is_empty());
    let cwd = non_empty("cwd");

    if let Some(event) = claude_event(str_field(raw, "hookEventName").unwrap_or(""), raw) {
        out.insert("hook_event_name".into(), event.into());
    }

    if let Some(session) = non_empty("conversationId") {
        out.insert("session_id".into(), session.into());
    }

    if let Some(dir) = cwd {
        out.insert("cwd".into(), dir.into());
    }

    if raw.get("continuationActive") == Some(&Value::Bool(true))
        || raw.get("continuation_active") == Some(&Value::Bool(true))
    {
        out.insert("stop_hook_active".into(), true.into());
    }

    let call = raw.get("toolCall").filter(|call| call.is_object());

    if let Some((call, name)) = call.and_then(|call| {
        str_field(call, "name")
            .filter(|name| !name.is_empty())
            .map(|name| (call, name))
    }) {
        let args = call
            .get("args")
            .filter(|arguments| arguments.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}));
        let tool = claude_tool(name, &args, cwd);

        out.insert("tool_name".into(), tool.name.into());
        out.insert("tool_input".into(), tool.input);

        if let Some(own) = tool.cwd {
            out.insert("cwd".into(), own.into());
        }

        if let Some(dir) = cwd.filter(|dir| out.get("cwd").and_then(Value::as_str) != Some(dir)) {
            out.insert("agent_cwd".into(), dir.into());
        }

        if let Some(id) = str_field(call, "id").filter(|index| !index.is_empty()) {
            out.insert("tool_use_id".into(), id.into());
        }
    }

    Value::Object(out)
}

/// agy's `PreToolUse` answer as text to print: a deny with its reason, or nothing to leave the call to agy's own check, since agy reads `{}` as a deny.
#[must_use]
pub fn tool_decision(reason: Option<&str>) -> String {
    reason
        .filter(|reason| !reason.is_empty())
        .map_or_else(String::new, |reason| {
            json!({ "decision": "deny", "reason": reason }).to_string()
        })
}

/// A Stop answer that keeps agy working: its `continue`, the equivalent of Claude's `block`.
#[must_use]
pub fn continue_reply(reason: &str) -> Value {
    json!({ "decision": "continue", "reason": reason })
}
