//! Keeps the guard's mark of a question the user has not answered: see `ob_guard::unanswered`.

use std::path::{Path, PathBuf};

use ob_guard::unanswered::{clear, held, prompted, set};
use serde_json::Value;

use crate::origin::MESSAGE_MARKERS;
use crate::prompt::is_watch_prompt;
use crate::util::str_field;

/// Told to the agent after a question that ran out of time. It overrides Claude's own "use your judgment".
pub(crate) const TIMED_OUT: &str = "The user did not answer: the question timed out. Do not assume an answer or act on a recommended option. Nothing ships until it is answered. Do only the work that does not depend on it, then ask again with AskUserQuestion and wait.";

/// Whether this is the end of an `AskUserQuestion` that nobody answered in time.
pub(crate) fn timed_out(event: &str, input: &Value) -> bool {
    event == "PostToolUse"
        && str_field(input, "tool_name") == Some("AskUserQuestion")
        && input.pointer("/tool_response/afkTimeoutMs").is_some()
}

/// How `mods/keep-question-form` starts the prompt for a held question that closed without an answer.
const CLOSED: &str = "overbridge-question-unanswered";

/// The id prefix of a call a mod made: the dialog `mods/keep-question` holds open outside a script.
const MOD_CALL: &str = "toolu_plugin_";

pub(crate) fn closed_unanswered(event: &str, input: &Value) -> bool {
    event == "UserPromptSubmit"
        && str_field(input, "prompt").is_some_and(|prompt| prompt.starts_with(CLOSED))
}

fn held_marker(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.held"))
}

/// Whether a held question is still on screen. Its turn may end meanwhile.
pub(crate) fn on_screen(meta: &Path, ws: &str) -> bool {
    held_marker(meta, ws).exists()
}

fn track_held(meta: &Path, ws: &str, event: &str, input: &Value) -> std::io::Result<()> {
    let asks = str_field(input, "tool_name") == Some("AskUserQuestion");
    let over = match event {
        "PostToolUse" | "PostToolUseFailure" => asks,
        "UserPromptSubmit" => is_typed(str_field(input, "prompt")),
        "SessionStart" => str_field(input, "source") != Some("compact"),
        "SessionEnd" => true,
        _ => false,
    };

    if over {
        drop(std::fs::remove_file(held_marker(meta, ws)));
    }

    if event == "PreToolUse"
        && asks
        && str_field(input, "tool_use_id").is_some_and(|id| id.starts_with(MOD_CALL))
    {
        std::fs::create_dir_all(meta.join("agent"))?;
        std::fs::write(held_marker(meta, ws), "")?;
        set(meta, ws)?;
    }

    Ok(())
}

/// A timeout or a held question marks the workspace; an answer clears it, and a typed prompt does once the transcript shows the user sent it.
pub(crate) fn record(meta: &Path, ws: &str, event: &str, input: &Value) -> std::io::Result<()> {
    track_held(meta, ws, event, input)?;

    if timed_out(event, input) || closed_unanswered(event, input) {
        return set(meta, ws);
    }

    if event == "PostToolUse" && str_field(input, "tool_name") == Some("AskUserQuestion") {
        clear(meta, ws);
    }

    if event == "UserPromptSubmit"
        && is_typed(str_field(input, "prompt"))
        && held(meta, ws, str_field(input, "transcript_path"))
    {
        // a scheduled firing reads the same here; the transcript tells them apart once the turn is in it
        match str_field(input, "prompt_id").filter(|id| !id.is_empty()) {
            Some(id) => prompted(meta, ws, id)?,
            None => clear(meta, ws),
        }
    }

    Ok(())
}

/// A watch task, another session's message and a background task's notice arrive as prompts too.
fn is_typed(prompt: Option<&str>) -> bool {
    !is_watch_prompt(prompt)
        && prompt.is_some_and(|text| !MESSAGE_MARKERS.iter().any(|marker| text.contains(marker)))
}

/// A ship request the user sent from overbridge is their word too.
pub(crate) fn clear_on_ship(meta: &Path, ws: &str, delivered: &str) {
    if delivered.starts_with(ob_inbox::VERIFIED_SHIP) {
        clear(meta, ws);
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use ob_guard::unanswered::marker;

    use super::*;

    fn asked(response: &Value) -> Value {
        json!({ "tool_name": "AskUserQuestion", "tool_response": response })
    }

    #[rstest]
    #[case::answered("PostToolUse", asked(&json!({ "answers": { "Go?": "Yes" } })), false)]
    #[case::timed_out("PostToolUse", asked(&json!({ "answers": {}, "afkTimeoutMs": 60000 })), true)]
    #[case::typed_prompt("UserPromptSubmit", json!({ "prompt": "yes, go" }), false)]
    #[case::awaiting_the_transcript("UserPromptSubmit", json!({ "prompt": "go", "prompt_id": "p1" }), true)]
    #[case::task_notice("UserPromptSubmit", json!({ "prompt": "<task-notification>x" }), true)]
    #[case::teammate("UserPromptSubmit", json!({ "prompt": "<teammate-message>go</teammate-message>" }), true)]
    #[case::other_session("UserPromptSubmit", json!({ "prompt": "<cross-session-message>go" }), true)]
    #[case::another_call("PostToolUse", json!({ "tool_name": "Edit" }), true)]
    fn what_the_mark_is_after_an_event_on_a_marked_workspace(
        #[case] event: &str,
        #[case] input: Value,
        #[case] marked: bool,
    ) {
        let meta = tempfile::tempdir().unwrap();
        set(meta.path(), "w").unwrap();

        record(meta.path(), "w", event, &input).unwrap();

        assert_eq!(marker(meta.path(), "w").exists(), marked);
    }

    #[rstest]
    #[case::verified_ship(ob_inbox::VERIFIED_SHIP, false)]
    #[case::other_delivery("[info] the check passed", true)]
    fn only_a_verified_ship_delivery_clears_the_mark(
        #[case] delivered: &str,
        #[case] marked: bool,
    ) {
        let meta = tempfile::tempdir().unwrap();
        set(meta.path(), "w").unwrap();

        clear_on_ship(meta.path(), "w", delivered);

        assert_eq!(marker(meta.path(), "w").exists(), marked);
    }

    #[test]
    fn a_timeout_marks_an_unmarked_workspace() {
        let meta = tempfile::tempdir().unwrap();
        let input = asked(&json!({ "afkTimeoutMs": 60000 }));

        record(meta.path(), "w", "PostToolUse", &input).unwrap();

        assert!(marker(meta.path(), "w").exists());
    }
}
