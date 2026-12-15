//! Which events this binary records and which it hands to the TypeScript hook.

use serde_json::Value;

use crate::util::str_field;

/// What to do with a hook payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Record it here.
    Handle,
    /// Run the TypeScript hook on it.
    Exec,
}

/// The events this crate records: every one Claude sends. An event it does not know goes to the TypeScript hook.
const HANDLED: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "PermissionRequest",
    "SessionStart",
    "UserPromptSubmit",
    "Stop",
    "SessionEnd",
    "PreCompact",
    "PostCompact",
    "SubagentStart",
    "SubagentStop",
];

/// Route a payload.
#[must_use]
pub fn route(input: &Value) -> Route {
    let event = str_field(input, "hook_event_name").unwrap_or("");

    if !HANDLED.contains(&event) {
        return Route::Exec;
    }

    Route::Handle
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case("PreToolUse", Route::Handle)]
    #[case("PostToolUse", Route::Handle)]
    #[case("PostToolUseFailure", Route::Handle)]
    #[case("Notification", Route::Handle)]
    #[case("PermissionRequest", Route::Handle)]
    #[case("SessionStart", Route::Handle)]
    #[case("UserPromptSubmit", Route::Handle)]
    #[case("Stop", Route::Handle)]
    #[case("SubagentStart", Route::Handle)]
    #[case("SubagentStop", Route::Handle)]
    #[case("SessionEnd", Route::Handle)]
    #[case("PreCompact", Route::Handle)]
    #[case("PostCompact", Route::Handle)]
    #[case("SomethingNew", Route::Exec)]
    #[case("", Route::Exec)]
    fn by_event(#[case] event: &str, #[case] want: Route) {
        assert_eq!(route(&json!({"hook_event_name": event})), want);
    }
}
