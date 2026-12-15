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

/// Route a payload. A failed call whose error says a file is missing runs TypeScript, which names where it probably is;
/// `no_missing_hint` is `OVERBRIDGE_NO_MISSING_HINT` being set, and `has_name` whether the hook runs in a workspace.
#[must_use]
pub fn route(input: &Value, has_name: bool, no_missing_hint: bool) -> Route {
    let event = str_field(input, "hook_event_name").unwrap_or("");

    if !HANDLED.contains(&event) {
        return Route::Exec;
    }

    if event == "PostToolUseFailure"
        && has_name
        && !no_missing_hint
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
        assert_eq!(route(&json!({"hook_event_name": event}), true, false), want);
    }

    #[rstest]
    #[case("File does not exist.", true, false, Route::Exec)]
    #[case("ENOENT: no such file", true, false, Route::Exec)]
    #[case("File does not exist.", true, true, Route::Handle)]
    #[case("File does not exist.", false, false, Route::Handle)]
    #[case("exit 1", true, false, Route::Handle)]
    fn missing_file_hint(
        #[case] error: &str,
        #[case] named: bool,
        #[case] off: bool,
        #[case] want: Route,
    ) {
        assert_eq!(
            route(
                &json!({"hook_event_name": "PostToolUseFailure", "error": error}),
                named,
                off
            ),
            want
        );
    }
}
