//! A `-p` session starts without complaint when its settings are missing or broken, so the host asks
//! what was loaded and stops a session that has no guard hook.

use serde_json::{Value, json};

use crate::claude::field;
use crate::event::{ChatEvent, SlashCommand};

const SETTINGS: &str = "ob-settings";
const INITIALIZE: &str = "ob-initialize";

/// Sent before the first message; neither needs a model turn.
#[must_use]
pub fn gate_requests() -> [String; 2] {
    [(INITIALIZE, "initialize"), (SETTINGS, "get_settings")].map(|(id, subtype)| {
        json!({"type": "control_request", "request_id": id, "request": {"subtype": subtype}})
            .to_string()
    })
}

/// `None` for a line that is not the settings answer; `Some(false)` refuses the session.
#[must_use]
pub fn gate_answer(line: &str) -> Option<bool> {
    let value: Value = serde_json::from_str(line).ok()?;
    let response = value.get("response")?;
    let ours = value.get("type")?.as_str()? == "control_response"
        && response.get("request_id")?.as_str()? == SETTINGS;

    ours.then(|| guarded(response))
}

/// The command list, when `line` answers `initialize`.
#[must_use]
pub fn gate_commands(line: &str) -> Option<ChatEvent> {
    let value: Value = serde_json::from_str(line).ok()?;
    let response = value.get("response")?;
    if field(response, "request_id") != INITIALIZE {
        return None;
    }
    let commands = response
        .pointer("/response/commands")?
        .as_array()?
        .iter()
        .map(|command| SlashCommand {
            name: field(command, "name").to_owned(),
            description: field(command, "description").to_owned(),
            hint: field(command, "argumentHint").to_owned(),
            builtin: command.get("builtin").and_then(Value::as_bool) == Some(true),
        })
        .filter(|command| !command.name.is_empty() && !command.name.starts_with("__"))
        .collect();

    Some(ChatEvent::Commands { commands })
}

/// The hooks are on and the guard one runs for every tool.
fn guarded(response: &Value) -> bool {
    let off = response
        .pointer("/response/effective/disableAllHooks")
        .and_then(Value::as_bool)
        .unwrap_or_default();

    !off && response
        .pointer("/response/effective/hooks/PreToolUse")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("matcher").and_then(Value::as_str) == Some("*"))
        .filter_map(|entry| entry.get("hooks")?.as_array())
        .flatten()
        .filter_map(|hook| hook.get("args")?.as_array())
        .any(|args| args.iter().any(|arg| arg.as_str() == Some("guard")))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const GUARDED: &str = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"/bin/ob-hook","args":["guard","--record"]}]}]}}}}}"#;

    #[test]
    fn the_initialize_answer_lists_the_commands_less_internal_ones() {
        let line = r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-initialize","response":{"commands":[{"name":"compact","description":"Summarize","argumentHint":"<how>"},{"name":"__remote"}]}}}"#;

        assert_eq!(
            gate_commands(line),
            Some(ChatEvent::Commands {
                commands: vec![SlashCommand {
                    name: "compact".to_owned(),
                    description: "Summarize".to_owned(),
                    hint: "<how>".to_owned(),
                    builtin: false,
                }]
            })
        );
        assert_eq!(gate_commands(GUARDED), None);
    }

    #[rstest]
    #[case::guard_loaded(GUARDED, Some(true))]
    #[case::no_settings(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{},"errors":[]}}}"#,
        Some(false)
    )]
    #[case::other_hook_only(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"hooks":{"PreToolUse":[{"hooks":[{"command":"guard","args":["gate"]}]}]}}}}}"#,
        Some(false)
    )]
    #[case::hooks_disabled(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"disableAllHooks":true,"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"args":["guard"]}]}]}}}}}"#,
        Some(false)
    )]
    #[case::guard_on_one_tool(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-settings","response":{"effective":{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"args":["guard"]}]}]}}}}}"#,
        Some(false)
    )]
    #[case::an_error(
        r#"{"type":"control_response","response":{"subtype":"error","request_id":"ob-settings","error":"no"}}"#,
        Some(false)
    )]
    #[case::initialize_answer(
        r#"{"type":"control_response","response":{"subtype":"success","request_id":"ob-initialize"}}"#,
        None
    )]
    #[case::not_json("Error: bad settings", None)]
    fn only_a_loaded_guard_hook_passes(#[case] line: &str, #[case] want: Option<bool>) {
        assert_eq!(gate_answer(line), want);
    }
}
