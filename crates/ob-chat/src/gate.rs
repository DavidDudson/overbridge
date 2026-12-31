//! A `-p` session starts without complaint when its settings are missing or broken, so the host asks
//! what was loaded and stops a session that has no guard hook.

use serde_json::{Value, json};

const SETTINGS: &str = "ob-settings";

/// Sent before the first message; neither needs a model turn.
#[must_use]
pub fn gate_requests() -> [String; 2] {
    [("ob-initialize", "initialize"), (SETTINGS, "get_settings")].map(|(id, subtype)| {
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
