//! Which events this binary records and which it hands to the TypeScript hook.

use serde_json::Value;

use crate::history::is_not_found_error;
use crate::util::str_field;

/// What to do with a hook payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Record it here.
    Handle,
    /// Run the TypeScript hook on it.
    Exec,
}

/// The events this crate records. `UserPromptSubmit`, `Stop`, `SubagentStart`, `SubagentStop`, `SessionEnd`, `PreCompact` and
/// the rest need transcripts, snapshots or the nudges, and stay TypeScript.
const HANDLED: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "Notification",
    "PermissionRequest",
    "SessionStart",
];

/// Route a payload. A failed `Read` whose error says the file is missing runs TypeScript: it files the failure under a cause
/// (`missing (relative path)`) and hints where the file probably is, and history counts those causes whatever the hint switch says.
#[must_use]
pub fn route(input: &Value) -> Route {
    let event = str_field(input, "hook_event_name").unwrap_or("");

    if !HANDLED.contains(&event) {
        return Route::Exec;
    }

    if event == "PostToolUseFailure"
        && str_field(input, "tool_name") == Some("Read")
        && is_not_found_error(str_field(input, "error"))
    {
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
    #[case("UserPromptSubmit", Route::Exec)]
    #[case("Stop", Route::Exec)]
    #[case("SubagentStop", Route::Exec)]
    #[case("SessionEnd", Route::Exec)]
    #[case("PreCompact", Route::Exec)]
    #[case("SomethingNew", Route::Exec)]
    #[case("", Route::Exec)]
    fn by_event(#[case] event: &str, #[case] want: Route) {
        assert_eq!(route(&json!({"hook_event_name": event})), want);
    }

    #[rstest]
    #[case("Read", "File does not exist.", Route::Exec)]
    #[case("Read", "ENOENT: no such file", Route::Exec)]
    #[case("Bash", "bash: x: No such file or directory", Route::Handle)]
    #[case("Read", "exit 1", Route::Handle)]
    fn a_missing_read_runs_typescript(
        #[case] tool: &str,
        #[case] error: &str,
        #[case] want: Route,
    ) {
        assert_eq!(
            route(
                &json!({"hook_event_name": "PostToolUseFailure", "tool_name": tool, "error": error})
            ),
            want
        );
    }
}
