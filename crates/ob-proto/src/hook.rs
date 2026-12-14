//! Claude Code hook payloads as overbridge reads and writes them.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// The hook events overbridge records (`CLAUDE_EVENTS` in `src/history.ts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum HookEvent {
    SessionStart,
    UserPromptSubmit,
    PreToolUse,
    PostToolUse,
    PostToolUseFailure,
    Notification,
    Stop,
    SessionEnd,
    PreCompact,
    PostCompact,
    SubagentStart,
    SubagentStop,
}

/// What a hook receives on stdin. Every field is optional because the hook must tolerate
/// payloads from agents that omit them; unknown fields are kept in `extra`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct HookInput {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hook_event_name: Option<HookEvent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Set for agy, whose tool calls can name their own folder in `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_input: Option<Map<String, Value>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// A `PreToolUse` permission decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Allow,
    Deny,
    Ask,
}

/// The `hookSpecificOutput` object of a hook's stdout JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct HookSpecificOutput {
    pub hook_event_name: HookEvent,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_decision: Option<Permission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_decision_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_context: Option<String>,
}

/// A hook's stdout JSON. An allow with nothing to say prints nothing, so it is `None` at the call site.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct HookOutput {
    pub hook_specific_output: HookSpecificOutput,
}

/// The guard's verdict on one tool call, as recorded in fixtures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "verdict", rename_all = "lowercase")]
pub enum HookDecision {
    Allow,
    Block { reason: String },
    Nudge { context: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[test]
    fn input_keeps_unknown_fields() {
        let json = r#"{"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":"ls"},"session_id":"s1"}"#;
        let input: HookInput = serde_json::from_str(json).unwrap();
        assert_eq!(input.hook_event_name, Some(HookEvent::PreToolUse));
        assert_eq!(input.extra.get("session_id"), Some(&Value::from("s1")));
        assert_eq!(serde_json::to_string(&input).unwrap(), json);
    }

    #[test]
    fn empty_input_parses() {
        let input: HookInput = serde_json::from_str("{}").unwrap();
        assert_eq!(input, HookInput::default());
    }

    #[test]
    fn output_uses_claude_field_names() {
        let out = HookOutput {
            hook_specific_output: HookSpecificOutput {
                hook_event_name: HookEvent::PreToolUse,
                permission_decision: Some(Permission::Deny),
                permission_decision_reason: Some("no".into()),
                additional_context: None,
            },
        };
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"deny","permissionDecisionReason":"no"}}"#
        );
    }

    #[rstest]
    #[case(r#"{"verdict":"allow"}"#, HookDecision::Allow)]
    #[case(r#"{"verdict":"block","reason":"r"}"#, HookDecision::Block { reason: "r".into() })]
    #[case(r#"{"verdict":"nudge","context":"c"}"#, HookDecision::Nudge { context: "c".into() })]
    fn decision_round_trips(#[case] json: &str, #[case] want: HookDecision) {
        assert_eq!(serde_json::from_str::<HookDecision>(json).unwrap(), want);
        assert_eq!(serde_json::to_string(&want).unwrap(), json);
    }

    #[test]
    fn unknown_event_is_rejected() {
        assert!(serde_json::from_str::<HookInput>(r#"{"hook_event_name":"Nope"}"#).is_err());
    }
}
