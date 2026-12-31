use std::path::Path;

use serde_json::{Map, Value as Json, json};

use crate::plugins::PluginSettings;

/// Claude names its tools `mcp__overbridge__<tool>`.
const MCP_SERVER: &str = "overbridge";
/// The guard's `guard.browser-mcp` rule names its tools `mcp__chrome-devtools__*`.
const BROWSER_MCP_SERVER: &str = "chrome-devtools";

const QUESTION_TIMEOUT_KEY: &str = "askUserQuestionTimeout";

/// Plan-mode plans, relative to the agent's start folder.
pub const PLANS_DIR: &str = ".overbridge-plans";

/// Asked in every workspace: `gh pr merge` is not allowed, and the blanket overbridge rules must not allow it.
const MERGE_ASK: [&str; 2] = [
    "Bash(overbridge gh pr merge:*)",
    "mcp__overbridge__gh_pr_merge",
];

/// Asked every time in an admin workspace.
const ADMIN_ASK: [&str; 8] = [
    "Edit",
    "Write",
    "NotebookEdit",
    "Bash(git commit:*)",
    "Bash(git push:*)",
    "Bash(gh pr create:*)",
    "Bash(overbridge gh pr create:*)",
    "mcp__overbridge__gh_pr_create",
];

/// Actions a command pattern cannot express.
const AUTO_MODE_ALLOW: [&str; 3] = [
    "Requesting a Copilot review on the user's own PR (POST requested_reviewers) is allowed.",
    "Replying to and resolving review threads left by automated reviewers (Copilot and other bots) on the user's own PR is allowed. Never resolve a human's thread.",
    "Force-pushing with --force-with-lease to a feature branch of the user's own open PR, including through gh stack push, is allowed. Never force-push the default branch or another person's branch, and never use bare --force.",
];

/// Claude kills a hook at its timeout and carries on without it, so each gets one.
const GUARD_TIMEOUT_SECONDS: u64 = 30;
const HOOK_TIMEOUT_SECONDS: u64 = 15;
const STATE_HOOK_TIMEOUT_SECONDS: u64 = 60;

/// The inbox waiter lives as long as the session stays idle.
const INBOX_WAIT_SECONDS: u64 = 7 * 24 * 60 * 60;

/// Leaves room for the refusal before the hook times out.
const GATE_SLACK_SECONDS: u64 = 30;

const STATE_EVENTS: [&str; 8] = [
    "SessionStart",
    "UserPromptSubmit",
    "Notification",
    "SubagentStart",
    "SubagentStop",
    "PreCompact",
    "Stop",
    "SessionEnd",
];

const ARTIFACT_AUTO_OPEN_ENV: &str = "CLAUDE_CODE_ARTIFACT_AUTO_OPEN";

/// Keeps the terminal's own cursor at the input caret in place of a drawn inverse block.
const NATIVE_CURSOR_ENV: &str = "CLAUDE_CODE_ACCESSIBILITY";

/// Includes the commands the skills run that auto mode would otherwise block.
fn allowed_commands() -> Vec<String> {
    let mut out = vec![
        "Bash(overbridge:*)".to_owned(),
        format!("mcp__{MCP_SERVER}"),
        "Bash(gh pr create:*)".to_owned(),
        "Bash(gh pr edit:*)".to_owned(),
        "Bash(gh pr ready:*)".to_owned(),
    ];
    out.extend(
        ["init", "add", "link", "push", "submit", "sync", "rebase"]
            .iter()
            .map(|sub| format!("Bash(gh stack {sub}:*)")),
    );

    out
}

#[derive(Clone, Copy, Debug)]
pub struct HookSettings<'set> {
    pub bin: Option<&'set str>,
    /// The root config's `agent-gate.wait-seconds`.
    pub gate_wait_seconds: u64,
    /// Set when `request.prompts` is on.
    pub prompt_seconds: Option<u64>,
}

/// Exec form: with `args`, Claude starts `bin` itself and no shell.
fn command_hook(bin: &str, args: &[&str], timeout: u64) -> Json {
    json!({ "type": "command", "command": bin, "args": args, "timeout": timeout })
}

fn waiter(bin: &str, args: &[&str]) -> Json {
    json!({
        "type": "command",
        "command": bin,
        "args": args,
        "asyncRewake": true,
        "timeout": INBOX_WAIT_SECONDS,
    })
}

fn permission_gate(bin: &str, seconds: u64) -> Json {
    command_hook(
        bin,
        &["permission-gate"],
        seconds.saturating_add(GATE_SLACK_SECONDS),
    )
}

/// All run by `ob-hook`; no binary means no hooks.
#[must_use]
pub fn agent_state_hooks(settings: &HookSettings<'_>) -> Json {
    let Some(bin) = settings.bin else {
        return json!({});
    };
    let recorder = |timeout: u64| command_hook(bin, &[], timeout);
    let wait = settings.gate_wait_seconds.to_string();
    let gate = command_hook(
        bin,
        &["agent-gate", "--wait-seconds", wait.as_str()],
        settings
            .gate_wait_seconds
            .saturating_add(GATE_SLACK_SECONDS),
    );
    let state = json!([{ "hooks": [recorder(STATE_HOOK_TIMEOUT_SECONDS)] }]);
    let mut out = Map::new();
    out.insert(
        "PreToolUse".to_owned(),
        json!([
            { "matcher": "*", "hooks": [command_hook(bin, &["guard", "--record"], GUARD_TIMEOUT_SECONDS)] },
            { "matcher": "Agent|Task", "hooks": [gate] },
        ]),
    );

    for event in STATE_EVENTS {
        out.insert(event.to_owned(), state.clone());
    }
    // a prompt and a tool call restart the waiter too: an interrupted or failed turn ends with no Stop
    for event in ["SessionStart", "UserPromptSubmit", "Stop"] {
        out.insert(
            event.to_owned(),
            json!([{ "hooks": [recorder(STATE_HOOK_TIMEOUT_SECONDS), waiter(bin, &["inbox-wait"])] }]),
        );
    }
    out.insert(
        "PermissionRequest".to_owned(),
        settings.prompt_seconds.map_or_else(
            || state.clone(),
            |seconds| {
                json!([{ "hooks": [recorder(HOOK_TIMEOUT_SECONDS), permission_gate(bin, seconds)] }])
            },
        ),
    );
    out.insert(
        "PostToolUse".to_owned(),
        json!([{ "matcher": "*", "hooks": [
            recorder(HOOK_TIMEOUT_SECONDS),
            waiter(bin, &["inbox-wait", "--if-none"]),
        ] }]),
    );
    out.insert(
        "PostToolUseFailure".to_owned(),
        json!([{ "matcher": "*", "hooks": [recorder(HOOK_TIMEOUT_SECONDS)] }]),
    );
    out.insert(
        "PermissionDenied".to_owned(),
        json!([{ "matcher": "*", "hooks": [recorder(HOOK_TIMEOUT_SECONDS)] }]),
    );
    for event in ["PostToolBatch", "Interrupt", "StopFailure"] {
        out.insert(event.to_owned(), state.clone());
    }

    Json::Object(out)
}

#[derive(Clone, Copy, Debug)]
pub struct WorkspaceSettings<'set> {
    pub name: &'set str,
    pub root: &'set Path,
    /// The agent's `TMPDIR`.
    pub scratch: &'set Path,
    pub plugins: &'set PluginSettings,
    pub admin: bool,
    /// The `guard.local-dirs` a local-dir workspace reads unasked; empty for any other.
    pub local_reads: &'set [String],
    pub hooks: &'set Json,
    /// Enabled without Claude asking.
    pub mcp_servers: &'set [String],
    /// The agent's Bash call limit: the outermost timeout, so longer than any check's.
    pub bash_timeout_ms: u64,
    /// Claude's `askUserQuestionTimeout`.
    pub question_timeout: &'set str,
}

/// For `<workspace>/.claude/settings.json`, with a trailing newline.
#[must_use]
pub fn workspace_settings(settings: &WorkspaceSettings<'_>) -> String {
    let scratch = settings.scratch.display().to_string();
    let mut out = Map::new();
    out.insert(
        "env".to_owned(),
        json!({
            "OVERBRIDGE_NAME": settings.name,
            "OVERBRIDGE_ROOT": settings.root.display().to_string(),
            "TMPDIR": scratch,
            "CLAUDE_CODE_TMPDIR": scratch,
            "BASH_DEFAULT_TIMEOUT_MS": settings.bash_timeout_ms.to_string(),
            "BASH_MAX_TIMEOUT_MS": settings.bash_timeout_ms.to_string(),
            ARTIFACT_AUTO_OPEN_ENV: "0",
            NATIVE_CURSOR_ENV: "1",
        }),
    );
    settings.plugins.extend_into(&mut out);
    out.insert("plansDirectory".to_owned(), json!(PLANS_DIR));
    out.insert(
        QUESTION_TIMEOUT_KEY.to_owned(),
        json!(settings.question_timeout),
    );
    let admin: &[&str] = if settings.admin { &ADMIN_ASK } else { &[] };
    let ask = [admin, &MERGE_ASK].concat();
    let reads = settings
        .local_reads
        .iter()
        .map(|dir| format!("Read({}/**)", dir.trim_end_matches('/')));
    let allow: Vec<String> = allowed_commands().into_iter().chain(reads).collect();
    out.insert(
        "permissions".to_owned(),
        json!({ "allow": allow, "ask": ask }),
    );
    out.insert(
        "autoMode".to_owned(),
        json!({ "allow": std::iter::once("$defaults").chain(AUTO_MODE_ALLOW).collect::<Vec<_>>() }),
    );
    out.insert("hooks".to_owned(), settings.hooks.clone());

    if !settings.mcp_servers.is_empty() {
        out.insert(
            "enabledMcpjsonServers".to_owned(),
            json!(settings.mcp_servers),
        );
    }

    pretty(&Json::Object(out))
}

#[derive(Clone, Copy, Debug)]
pub struct OrchestrationSettings<'set> {
    /// The agent-state hook records state under this name.
    pub tab: &'set str,
    pub root: &'set Path,
    pub plugins: &'set PluginSettings,
    pub hooks: &'set Json,
    pub plans_dir: &'set Path,
    /// Claude's `askUserQuestionTimeout`.
    pub question_timeout: &'set str,
}

#[must_use]
pub fn orchestration_settings(settings: &OrchestrationSettings<'_>) -> String {
    let mut out = Map::new();
    out.insert(
        "env".to_owned(),
        json!({
            "OVERBRIDGE_TAB": settings.tab,
            "OVERBRIDGE_ROOT": settings.root.display().to_string(),
            "OVERBRIDGE_NAME": "",
            ARTIFACT_AUTO_OPEN_ENV: "0",
            NATIVE_CURSOR_ENV: "1",
        }),
    );
    out.insert("hooks".to_owned(), settings.hooks.clone());
    settings.plugins.extend_into(&mut out);
    out.insert(
        "plansDirectory".to_owned(),
        json!(settings.plans_dir.display().to_string()),
    );
    out.insert(
        QUESTION_TIMEOUT_KEY.to_owned(),
        json!(settings.question_timeout),
    );

    pretty(&Json::Object(out))
}

#[must_use]
pub fn plugins_settings_file(plugins: &PluginSettings, question_timeout: &str) -> String {
    let mut settings = plugins.to_json();

    if let Some(map) = settings.as_object_mut() {
        map.insert(QUESTION_TIMEOUT_KEY.to_owned(), question_timeout.into());
    }

    pretty(&settings)
}

/// The `--mcp-config` JSON for `ob mcp`; `browser` adds `ob browser mcp` for the workspace's browser panel.
///
/// No server when `ob` is not installed.
#[must_use]
pub fn mcp_config(bin: Option<&str>, browser: bool) -> String {
    let servers = bin.map_or_else(
        || json!({}),
        |bin| {
            let mut servers =
                json!({ MCP_SERVER: { "type": "stdio", "command": bin, "args": ["mcp"] } });

            if let (true, Some(map)) = (browser, servers.as_object_mut()) {
                map.insert(
                    BROWSER_MCP_SERVER.to_owned(),
                    json!({ "type": "stdio", "command": bin, "args": ["browser", "mcp"] }),
                );
            }

            servers
        },
    );

    json!({ "mcpServers": servers }).to_string()
}

pub(crate) fn pretty(value: &Json) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');

    text
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use serde_json::{Value as Json, json};

    use super::{
        HookSettings, OrchestrationSettings, WorkspaceSettings, agent_state_hooks, mcp_config,
        orchestration_settings, workspace_settings,
    };
    use crate::plugins::PluginSettings;

    fn settings(bin: Option<&str>, prompt_seconds: Option<u64>) -> HookSettings<'_> {
        HookSettings {
            bin,
            gate_wait_seconds: 600,
            prompt_seconds,
        }
    }

    fn keys(value: &Json) -> Vec<&str> {
        value
            .as_object()
            .into_iter()
            .flat_map(|map| map.keys().map(String::as_str))
            .collect()
    }

    #[test]
    fn hooks_keep_their_order_and_timeouts_and_name_no_shell() {
        let hooks = agent_state_hooks(&settings(Some("/bin/ob-hook"), None));

        assert_eq!(
            keys(&hooks),
            [
                "PreToolUse",
                "SessionStart",
                "UserPromptSubmit",
                "Notification",
                "SubagentStart",
                "SubagentStop",
                "PreCompact",
                "Stop",
                "SessionEnd",
                "PermissionRequest",
                "PostToolUse",
                "PostToolUseFailure",
                "PermissionDenied",
                "PostToolBatch",
                "Interrupt",
                "StopFailure"
            ]
        );
        assert_eq!(
            hooks["PreToolUse"],
            json!([
                { "matcher": "*", "hooks": [{ "type": "command", "command": "/bin/ob-hook", "args": ["guard", "--record"], "timeout": 30 }] },
                { "matcher": "Agent|Task", "hooks": [{ "type": "command", "command": "/bin/ob-hook", "args": ["agent-gate", "--wait-seconds", "600"], "timeout": 630 }] },
            ])
        );
        assert_eq!(
            hooks["Stop"],
            json!([{ "hooks": [
                { "type": "command", "command": "/bin/ob-hook", "args": [], "timeout": 60 },
                { "type": "command", "command": "/bin/ob-hook", "args": ["inbox-wait"], "asyncRewake": true, "timeout": 604_800 },
            ] }])
        );
        assert_eq!(hooks["SessionStart"], hooks["Stop"]);
        assert_eq!(hooks["UserPromptSubmit"], hooks["Stop"]);
        assert_eq!(
            hooks["PostToolUse"][0]["hooks"][1]["args"],
            json!(["inbox-wait", "--if-none"])
        );
        assert_eq!(
            hooks["PermissionRequest"],
            json!([{ "hooks": [{ "type": "command", "command": "/bin/ob-hook", "args": [], "timeout": 60 }] }])
        );
        assert_eq!(
            hooks["PostToolUseFailure"],
            json!([{ "matcher": "*", "hooks": [{ "type": "command", "command": "/bin/ob-hook", "args": [], "timeout": 15 }] }])
        );
    }

    #[test]
    fn a_permission_prompt_adds_its_gate_after_the_recorder() {
        let hooks = agent_state_hooks(&settings(Some("/opt/my bin/ob-hook"), Some(120)));

        assert_eq!(
            hooks["PermissionRequest"],
            json!([{ "hooks": [
                { "type": "command", "command": "/opt/my bin/ob-hook", "args": [], "timeout": 15 },
                { "type": "command", "command": "/opt/my bin/ob-hook", "args": ["permission-gate"], "timeout": 150 },
            ] }])
        );
    }

    #[test]
    fn with_no_hook_binary_there_are_no_hooks_even_with_prompts_on() {
        assert_eq!(agent_state_hooks(&settings(None, None)), json!({}));
        assert_eq!(agent_state_hooks(&settings(None, Some(10))), json!({}));
    }

    #[test]
    fn a_workspace_settings_file_is_what_json_stringify_wrote() {
        let hooks = json!({});
        let plugins = PluginSettings::default();
        let mcp = vec!["db".to_owned()];
        let text = workspace_settings(&WorkspaceSettings {
            name: "w1",
            root: Path::new("/r"),
            scratch: Path::new("/r/.overbridge/tmp/w1"),
            plugins: &plugins,
            admin: true,
            local_reads: &["~/notes/".to_owned()],
            hooks: &hooks,
            mcp_servers: &mcp,
            bash_timeout_ms: 1_860_000,
            question_timeout: "never",
        });

        assert_eq!(
            text,
            r#"{
  "env": {
    "OVERBRIDGE_NAME": "w1",
    "OVERBRIDGE_ROOT": "/r",
    "TMPDIR": "/r/.overbridge/tmp/w1",
    "CLAUDE_CODE_TMPDIR": "/r/.overbridge/tmp/w1",
    "BASH_DEFAULT_TIMEOUT_MS": "1860000",
    "BASH_MAX_TIMEOUT_MS": "1860000",
    "CLAUDE_CODE_ARTIFACT_AUTO_OPEN": "0",
    "CLAUDE_CODE_ACCESSIBILITY": "1"
  },
  "plansDirectory": ".overbridge-plans",
  "askUserQuestionTimeout": "never",
  "permissions": {
    "allow": [
      "Bash(overbridge:*)",
      "mcp__overbridge",
      "Bash(gh pr create:*)",
      "Bash(gh pr edit:*)",
      "Bash(gh pr ready:*)",
      "Bash(gh stack init:*)",
      "Bash(gh stack add:*)",
      "Bash(gh stack link:*)",
      "Bash(gh stack push:*)",
      "Bash(gh stack submit:*)",
      "Bash(gh stack sync:*)",
      "Bash(gh stack rebase:*)",
      "Read(~/notes/**)"
    ],
    "ask": [
      "Edit",
      "Write",
      "NotebookEdit",
      "Bash(git commit:*)",
      "Bash(git push:*)",
      "Bash(gh pr create:*)",
      "Bash(overbridge gh pr create:*)",
      "mcp__overbridge__gh_pr_create",
      "Bash(overbridge gh pr merge:*)",
      "mcp__overbridge__gh_pr_merge"
    ]
  },
  "autoMode": {
    "allow": [
      "$defaults",
      "Requesting a Copilot review on the user's own PR (POST requested_reviewers) is allowed.",
      "Replying to and resolving review threads left by automated reviewers (Copilot and other bots) on the user's own PR is allowed. Never resolve a human's thread.",
      "Force-pushing with --force-with-lease to a feature branch of the user's own open PR, including through gh stack push, is allowed. Never force-push the default branch or another person's branch, and never use bare --force."
    ]
  },
  "hooks": {},
  "enabledMcpjsonServers": [
    "db"
  ]
}
"#
        );
    }

    #[test]
    fn an_orchestration_tab_has_no_workspace_name_and_its_plans_in_the_meta_dir() {
        let hooks = json!({});
        let plugins = PluginSettings::default();
        let text = orchestration_settings(&OrchestrationSettings {
            tab: "tabx",
            root: Path::new("/r"),
            plugins: &plugins,
            hooks: &hooks,
            plans_dir: Path::new("/r/.overbridge/orchestration/plans"),
            question_timeout: "5m",
        });

        assert_eq!(
            text,
            r#"{
  "env": {
    "OVERBRIDGE_TAB": "tabx",
    "OVERBRIDGE_ROOT": "/r",
    "OVERBRIDGE_NAME": "",
    "CLAUDE_CODE_ARTIFACT_AUTO_OPEN": "0",
    "CLAUDE_CODE_ACCESSIBILITY": "1"
  },
  "hooks": {},
  "plansDirectory": "/r/.overbridge/orchestration/plans",
  "askUserQuestionTimeout": "5m"
}
"#
        );
    }

    #[test]
    fn the_tool_server_config_is_compact_and_empty_without_ob() {
        assert_eq!(
            mcp_config(Some("/bin/ob"), false),
            r#"{"mcpServers":{"overbridge":{"type":"stdio","command":"/bin/ob","args":["mcp"]}}}"#
        );
        assert_eq!(mcp_config(None, true), r#"{"mcpServers":{}}"#);
    }

    #[test]
    fn the_browser_server_is_added_only_when_asked_for() {
        assert_eq!(
            mcp_config(Some("/bin/ob"), true),
            r#"{"mcpServers":{"overbridge":{"type":"stdio","command":"/bin/ob","args":["mcp"]},"chrome-devtools":{"type":"stdio","command":"/bin/ob","args":["browser","mcp"]}}}"#
        );
    }
}
