//! `<meta>/asks/<ws>.jsonl` (0600): each `AskUserQuestion` and how it ended, for the asks audit (`history --by asks`).
//! Secrets are blanked. With `keep` false a row holds no wording, only counts and times.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::{Map, Value, json};

use crate::prompt::append_private;
use crate::redact::redact_output;
use crate::unanswered;
use crate::util::{cut, str_field};

const ASK_TOOL: &str = "AskUserQuestion";
const MAX_TEXT_CHARS: usize = 1000;
const MAX_OPTION_CHARS: usize = 300;

/// Who asked, when, and whether wording may be kept.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Ask<'a> {
    pub meta: &'a Path,
    pub ws: &'a str,
    pub at: u64,
    pub keep: bool,
}

fn clean(text: &str, limit: usize) -> String {
    cut(&redact_output(&cut(text, limit.saturating_add(200))), limit)
}

fn field(value: &Value, key: &str, limit: usize) -> String {
    clean(str_field(value, key).unwrap_or(""), limit)
}

fn questions(input: &Value) -> &[Value] {
    input
        .pointer("/tool_input/questions")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn question(asked: &Value) -> Value {
    let options: Vec<Value> = asked
        .get("options")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|option| {
            json!({
                "label": field(option, "label", MAX_OPTION_CHARS),
                "description": field(option, "description", MAX_OPTION_CHARS),
            })
        })
        .collect();
    let mut row = json!({
        "header": field(asked, "header", MAX_OPTION_CHARS),
        "question": field(asked, "question", MAX_TEXT_CHARS),
        "options": options,
    });

    if asked.get("multiSelect").and_then(Value::as_bool) == Some(true)
        && let Some(map) = row.as_object_mut()
    {
        map.insert("multi".into(), true.into());
    }

    row
}

/// The text of an answer: a string, or a list of picks.
fn picked(value: Option<&Value>) -> String {
    let text = match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(picks)) => picks
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", "),
        _ => String::new(),
    };

    clean(&text, MAX_TEXT_CHARS)
}

/// The answers in the order of the questions, each with the note typed beside it.
fn answers(input: &Value) -> Vec<Value> {
    let response = input.get("tool_response").unwrap_or(&Value::Null);

    questions(input)
        .iter()
        .map(|asked| {
            let key = str_field(asked, "question").unwrap_or("");
            let mut row =
                json!({ "answer": picked(response.get("answers").and_then(|all| all.get(key))) });
            let note = picked(
                response
                    .get("annotations")
                    .and_then(|all| all.get(key))
                    .and_then(|found| found.get("notes")),
            );

            if !note.is_empty()
                && let Some(map) = row.as_object_mut()
            {
                map.insert("note".into(), note.into());
            }

            row
        })
        .collect()
}

/// Record open held questions as unanswered, all of them or only `call`, once `deliver` takes their questions (empty when
/// wording is not kept). A refusal leaves them open for a later try. Other open rows are left alone: older sessions leave many
/// that were settled long ago.
pub(crate) fn close_open(
    ask: &Ask<'_>,
    call: Option<&str>,
    deliver: impl FnOnce(Vec<Value>) -> bool,
) -> std::io::Result<()> {
    let path = ask.meta.join("asks").join(format!("{}.jsonl", ask.ws));
    let text = match std::fs::read_to_string(path) {
        Err(fault) if fault.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        read => read?,
    };
    let rows: Vec<Value> = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let ended: BTreeSet<&str> = rows
        .iter()
        .filter(|row| str_field(row, "event") != Some("asked"))
        .filter_map(|row| str_field(row, "id"))
        .collect();
    let open: Vec<&Value> = rows
        .iter()
        .filter(|row| str_field(row, "event") == Some("asked"))
        .filter(|row| {
            str_field(row, "id").is_some_and(|id| {
                unanswered::held_call(id)
                    && !ended.contains(id)
                    && call.is_none_or(|only| only == id)
            })
        })
        .collect();

    let questions = || {
        open.iter()
            .filter(|_| ask.keep)
            .filter_map(|row| row.get("questions").and_then(Value::as_array))
            .flatten()
            .cloned()
            .collect()
    };

    if open.is_empty() || !deliver(questions()) {
        return Ok(());
    }

    open.iter().try_for_each(|row| {
        let closed = json!({ "at": ask.at, "event": "unanswered", "id": str_field(row, "id") });

        append_private(&ask.meta.join("asks"), ask.ws, &closed)
    })
}

/// Append the row for an `AskUserQuestion` hook event; any other call writes nothing. `event` is the hook's event name, or
/// `Refused` for a call the guard turned down.
pub(crate) fn record(ask: &Ask<'_>, event: &str, input: &Value) -> std::io::Result<()> {
    if str_field(input, "tool_name") != Some(ASK_TOOL) {
        return Ok(());
    }

    let id = str_field(input, "tool_use_id").unwrap_or("");
    // a held dialog has no way to be declined: closing it leaves the question unanswered
    let held = unanswered::held_call(id);
    let kind = match event {
        "PreToolUse" => "asked",
        "PostToolUse"
            if unanswered::timed_out(event, input) || (held && !unanswered::answered(input)) =>
        {
            "unanswered"
        }
        "PostToolUseFailure" if held => "unanswered",
        "PostToolUse" => "answered",
        "PostToolUseFailure" => "declined",
        "Refused" => "refused",
        _ => return Ok(()),
    };
    let mut row = Map::new();

    row.insert("at".into(), ask.at.into());
    row.insert("event".into(), kind.into());
    row.insert("id".into(), id.into());

    if kind == "asked" {
        row.insert("count".into(), questions(input).len().into());

        if ask.keep {
            let list: Vec<Value> = questions(input).iter().map(question).collect();

            row.insert("questions".into(), list.into());
        }
    } else if kind == "answered" && ask.keep {
        row.insert("answers".into(), answers(input).into());
    }

    append_private(&ask.meta.join("asks"), ask.ws, &Value::Object(row))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt as _;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn call() -> Value {
        json!({
            "tool_name": "AskUserQuestion",
            "tool_use_id": "t1",
            "tool_input": { "questions": [{
                "header": "Ship",
                "question": "Use token=abc12?",
                "options": [{ "label": "Yes", "description": "go" }],
            }] },
            "tool_response": { "answers": { "Use token=abc12?": "password=hunter2" } },
        })
    }

    #[rstest]
    #[case::queued(true, true, 1, 1)]
    #[case::wording_no_longer_kept(false, true, 0, 1)]
    #[case::not_queued(true, false, 1, 0)]
    fn a_held_question_closes_once_its_reminder_is_taken(
        #[case] keep: bool,
        #[case] taken: bool,
        #[case] worded: usize,
        #[case] closed: usize,
    ) {
        let meta = tempfile::tempdir().unwrap();
        let mut ask = Ask {
            meta: meta.path(),
            ws: "w",
            at: 5,
            keep: true,
        };
        let mut held = call();
        held["tool_use_id"] = "toolu_plugin_1".into();
        record(&ask, "PreToolUse", &held).unwrap();
        ask.keep = keep;
        let mut got = None;

        close_open(&ask, None, |questions| {
            got = Some(questions.len());
            taken
        })
        .unwrap();

        let rows = fs::read_to_string(meta.path().join("asks/w.jsonl")).unwrap();
        assert_eq!(got, Some(worded));
        assert_eq!(rows.matches(r#""event":"unanswered""#).count(), closed);
    }

    #[rstest]
    #[case::asked(
        "PreToolUse",
        true,
        r#"{"at":5,"event":"asked","id":"t1","count":1,"questions":[{"header":"Ship","question":"Use token=***","options":[{"label":"Yes","description":"go"}]}]}"#
    )]
    #[case::answered(
        "PostToolUse",
        true,
        r#"{"at":5,"event":"answered","id":"t1","answers":[{"answer":"password=***"}]}"#
    )]
    #[case::no_wording("PreToolUse", false, r#"{"at":5,"event":"asked","id":"t1","count":1}"#)]
    #[case::declined("PostToolUseFailure", true, r#"{"at":5,"event":"declined","id":"t1"}"#)]
    #[case::refused("Refused", true, r#"{"at":5,"event":"refused","id":"t1"}"#)]
    fn a_row_is_private_and_redacted(#[case] event: &str, #[case] keep: bool, #[case] want: &str) {
        let meta = tempfile::tempdir().unwrap();
        let ask = Ask {
            meta: meta.path(),
            ws: "w",
            at: 5,
            keep,
        };

        record(&ask, event, &call()).unwrap();

        let file = meta.path().join("asks/w.jsonl");

        assert_eq!(fs::read_to_string(&file).unwrap(), format!("{want}\n"));
        assert_eq!(
            fs::metadata(file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
}
