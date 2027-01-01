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

/// How both `mods/keep-question*` start the prompt for a held question that closed without an answer.
const CLOSED: &str = "overbridge-question-unanswered";

/// The id prefix of a call a mod made: the dialog `mods/keep-question` holds open outside a script.
const MOD_CALL: &str = "toolu_plugin_";

const ASK_TOOL: &str = "AskUserQuestion";

/// How `mods/keep-question-form` starts the prompt that carries the answers, which no one typed.
const ANSWERED: &str = "Answers to your question:";

pub(crate) fn answered(input: &Value) -> bool {
    input
        .pointer("/tool_response/answers")
        .and_then(Value::as_object)
        .is_some_and(|all| !all.is_empty())
}

/// A held dialog that ended with no answer in it.
fn ended_unanswered(event: &str, input: &Value) -> bool {
    str_field(input, "tool_name") == Some(ASK_TOOL)
        && str_field(input, "tool_use_id").is_some_and(held_call)
        && match event {
            "PostToolUse" => !answered(input),
            "PostToolUseFailure" => true,
            _ => false,
        }
}

pub(crate) fn held_call(id: &str) -> bool {
    id.starts_with(MOD_CALL)
        && id
            .chars()
            .all(|next| next.is_ascii_alphanumeric() || next == '_' || next == '-')
}

/// The call a closed-question prompt names. A question that was never shown names none.
pub(crate) fn closed_id(input: &Value) -> Option<&str> {
    str_field(input, "prompt")?
        .strip_prefix(CLOSED)?
        .strip_prefix(' ')?
        .split(':')
        .next()
        .filter(|id| held_call(id))
}

pub(crate) fn closed_unanswered(event: &str, input: &Value) -> bool {
    event == "UserPromptSubmit"
        && str_field(input, "prompt").is_some_and(|prompt| prompt.starts_with(CLOSED))
}

/// One marker per held call, so ending one question leaves the others held.
fn held_dir(meta: &Path, ws: &str) -> PathBuf {
    meta.join("agent").join(format!("{ws}.held"))
}

/// Whether a held question is still on screen. Its turn may end meanwhile.
pub(crate) fn on_screen(meta: &Path, ws: &str) -> bool {
    std::fs::read_dir(held_dir(meta, ws)).is_ok_and(|mut held| held.next().is_some())
}

fn track_held(meta: &Path, ws: &str, event: &str, input: &Value) -> std::io::Result<()> {
    let asks = str_field(input, "tool_name") == Some(ASK_TOOL);
    let call = str_field(input, "tool_use_id").filter(|id| asks && held_call(id));
    let dir = held_dir(meta, ws);
    let ended = match event {
        "PostToolUse" | "PostToolUseFailure" => call,
        "UserPromptSubmit" => closed_id(input),
        _ => None,
    };
    // a prompt ends no dialog: a scheduled firing reads like typed text
    let all_over = match event {
        "SessionStart" => str_field(input, "source") != Some("compact"),
        "SessionEnd" => true,
        _ => false,
    };

    if let Some(id) = ended {
        drop(std::fs::remove_file(dir.join(id)));
    }

    if all_over {
        drop(std::fs::remove_dir_all(&dir));
    }

    if event == "PreToolUse"
        && let Some(id) = call
    {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(id), "")?;
        set(meta, ws)?;
    }

    Ok(())
}

/// A timeout or a held question marks the workspace; an answer clears it, and a typed prompt does once the transcript shows the user sent it.
pub(crate) fn record(meta: &Path, ws: &str, event: &str, input: &Value) -> std::io::Result<()> {
    // parallel calls run their hooks at once: a clear must not follow another question's mark
    let lock = crate::calls::lock_named(meta, &format!("{ws}.held.lock"));

    track_held(meta, ws, event, input)?;

    if timed_out(event, input) || closed_unanswered(event, input) || ended_unanswered(event, input)
    {
        return set(meta, ws);
    }

    if event == "PostToolUse"
        && str_field(input, "tool_name") == Some(ASK_TOOL)
        && lock.is_some()
        && !on_screen(meta, ws)
    {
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
        && prompt.is_some_and(|text| {
            !text.starts_with(ANSWERED)
                && !MESSAGE_MARKERS.iter().any(|marker| text.contains(marker))
        })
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
    #[case::held_with_no_answer("PostToolUse", json!({ "tool_name": "AskUserQuestion", "tool_use_id": "toolu_plugin_1", "tool_response": { "answers": {} } }), true)]
    #[case::mod_answers("UserPromptSubmit", json!({ "prompt": "Answers to your question:\n- Go?\n  Yes" }), true)]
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

    #[rstest]
    #[case::its_own_end("PostToolUse", json!({ "tool_name": "AskUserQuestion", "tool_use_id": "toolu_plugin_1" }), false)]
    #[case::its_own_failure("PostToolUseFailure", json!({ "tool_name": "AskUserQuestion", "tool_use_id": "toolu_plugin_1" }), false)]
    #[case::closed_prompt("UserPromptSubmit", json!({ "prompt": "overbridge-question-unanswered toolu_plugin_1: dismissed" }), false)]
    #[case::any_prompt("UserPromptSubmit", json!({ "prompt": "stop" }), true)]
    #[case::restart("SessionStart", json!({ "source": "resume" }), false)]
    #[case::session_end("SessionEnd", json!({}), false)]
    #[case::another_question("PostToolUse", json!({ "tool_name": "AskUserQuestion", "tool_use_id": "toolu_plugin_2" }), true)]
    #[case::another_tool("PostToolUse", json!({ "tool_name": "Edit", "tool_use_id": "toolu_plugin_1" }), true)]
    #[case::task_notice("UserPromptSubmit", json!({ "prompt": "<task-notification>x" }), true)]
    #[case::compaction("SessionStart", json!({ "source": "compact" }), true)]
    fn what_ends_a_held_question(#[case] event: &str, #[case] input: Value, #[case] on: bool) {
        let meta = tempfile::tempdir().unwrap();
        let ask = json!({ "tool_name": "AskUserQuestion", "tool_use_id": "toolu_plugin_1" });
        record(meta.path(), "w", "PreToolUse", &ask).unwrap();

        record(meta.path(), "w", event, &input).unwrap();

        assert_eq!(on_screen(meta.path(), "w"), on);
    }

    #[rstest]
    #[case::hook_side(include_str!("../../../mods/keep-question/hooks/register.mjs"))]
    #[case::form_side(include_str!("../../../mods/keep-question-form/hooks/register.mjs"))]
    fn the_mods_start_the_closed_prompt_as_the_hook_reads_it(#[case] source: &str) {
        assert!(source.contains(CLOSED));
    }

    #[test]
    fn the_form_mod_starts_its_answers_as_the_hook_reads_them() {
        assert!(
            include_str!("../../../mods/keep-question-form/hooks/register.mjs").contains(ANSWERED)
        );
    }

    #[test]
    fn a_timeout_marks_an_unmarked_workspace() {
        let meta = tempfile::tempdir().unwrap();
        let input = asked(&json!({ "afkTimeoutMs": 60000 }));

        record(meta.path(), "w", "PostToolUse", &input).unwrap();

        assert!(marker(meta.path(), "w").exists());
    }
}
