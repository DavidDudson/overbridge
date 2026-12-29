//! The cron jobs and wake-ups an agent sets for itself, written to the automation log. A prompt is never copied out.

use std::fs::File;
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::Path;

use ob_automation::{AutomationSection, Log, Note, Query};
use ob_turn::usage::MAX_READ_BYTES;
use serde_json::Value;

use crate::util::str_field;

const TRIGGER: &str = "agent";
const CREATE: &str = "cron-create";

fn log(root: &Path, meta: &Path) -> Log {
    let parse = |text: &str| ob_config::parse_yaml(text, "config.yml").ok();

    Log::new(
        meta,
        AutomationSection::of_root(ob_config::read_root_text(&root.join("config.yml")), parse),
    )
}

/// Log a finished `CronCreate`, `CronDelete` or `ScheduleWakeup` call; every other tool does nothing.
pub(crate) fn record_call(root: &Path, meta: &Path, ws: &str, input: &Value) {
    let tool_input = input.get("tool_input").unwrap_or(&Value::Null);
    let response = input.get("tool_response").unwrap_or(&Value::Null);
    let flag = |key| tool_input.get(key).and_then(Value::as_bool);

    let (action, target, reason) = match str_field(input, "tool_name") {
        Some("CronCreate") => {
            let cron = str_field(tool_input, "cron").unwrap_or("unknown schedule");
            let repeat = if flag("recurring").unwrap_or(true) {
                "recurring"
            } else {
                "one-shot"
            };

            (
                CREATE,
                str_field(response, "id"),
                format!("{cron}, {repeat}"),
            )
        }
        Some("CronDelete") => {
            let id = str_field(tool_input, "id");
            let was = id.and_then(|id| created(&log(root, meta), ws, id));
            let reason = was.unwrap_or_else(|| "schedule not in the log".to_owned());

            ("cron-delete", id, reason)
        }
        Some("ScheduleWakeup") if flag("stop") == Some(true) => {
            ("wakeup-stop", None, "loop ended".to_owned())
        }
        Some("ScheduleWakeup") => {
            // the runtime clamps the delay it was asked for
            let delay = response
                .get("clampedDelaySeconds")
                .and_then(Value::as_u64)
                .or_else(|| tool_input.get("delaySeconds").and_then(Value::as_u64));
            let reason = delay.map_or_else(
                || "unknown delay".to_owned(),
                |seconds| format!("in {seconds}s"),
            );

            ("wakeup-schedule", None, reason)
        }
        _ => return,
    };
    let note = Note::done((TRIGGER, action), &reason).ws(ws);

    log(root, meta).note(&target.map_or(note, |id| note.target(id)));
}

/// The schedule logged when this workspace created job `id`.
fn created(log: &Log, ws: &str, id: &str) -> Option<String> {
    let query = Query {
        workspace: Some(ws.to_owned()),
        action: Some(CREATE.to_owned()),
        ..Query::default()
    };

    std::iter::successors(Some(log.page(&query)), |page| {
        let cursor = Some(page.next.clone()?);

        Some(log.page(&Query {
            cursor,
            ..query.clone()
        }))
    })
    .flat_map(|page| page.entries)
    .find(|entry| entry.target.as_deref() == Some(id))
    .map(|entry| entry.reason)
}

/// The action for the turn `prompt_id` when a scheduled prompt started it. A firing reaches the hooks as an ordinary
/// `UserPromptSubmit`; only the transcript marks it, with `turnOrigin: "scheduled"`.
fn firing(transcript: &str, prompt_id: &str) -> Option<&'static str> {
    transcript
        .lines()
        .filter(|line| line.contains(prompt_id) && line.contains("\"turnOrigin\""))
        .find_map(|line| {
            let record: Value = serde_json::from_str(line).ok()?;

            if str_field(&record, "type") != Some("user")
                || str_field(&record, "promptId") != Some(prompt_id)
                || str_field(&record, "turnOrigin") != Some("scheduled")
            {
                return None;
            }

            // Claude Code's names: `loop_wakeup` for `ScheduleWakeup`, `schedule_wakeup` for a cron job
            match str_field(&record, "wakeupSource")? {
                "loop_wakeup" => Some("wakeup-fire"),
                "schedule_wakeup" => Some("cron-fire"),
                _ => None,
            }
        })
}

/// The end of the transcript, where the turn that just ended is.
fn tail(transcript: &str) -> std::io::Result<String> {
    let mut file = File::open(transcript)?;
    let from = file.metadata()?.len().saturating_sub(MAX_READ_BYTES);
    let mut bytes = Vec::new();

    file.seek(SeekFrom::Start(from))?;
    file.take(MAX_READ_BYTES).read_to_end(&mut bytes)?;

    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Log the turn that just ended or was interrupted, when a scheduled prompt started it.
pub(crate) fn record_firing(root: &Path, meta: &Path, ws: &str, input: &Value) {
    let (Some(transcript), Some(prompt_id)) = (
        str_field(input, "transcript_path"),
        str_field(input, "prompt_id").filter(|id| !id.is_empty()),
    ) else {
        return;
    };
    let Some(action) = tail(transcript)
        .ok()
        .and_then(|text| firing(&text, prompt_id))
    else {
        return;
    };

    log(root, meta).note(&Note::done((TRIGGER, action), "scheduled prompt fired").ws(ws));
}

#[cfg(test)]
mod tests {
    use ob_automation::Entry;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn entries(root: &Path) -> Vec<Entry> {
        log(root, root).page(&Query::default()).entries
    }

    fn call(root: &Path, tool: &str, tool_input: &Value, response: &Value) {
        let input = json!({"tool_name": tool, "tool_input": tool_input, "tool_response": response});

        record_call(root, root, "w", &input);
    }

    #[rstest]
    #[case::recurring(
        "CronCreate",
        json!({"cron": "*/5 * * * *", "prompt": "SECRET-PROMPT"}),
        json!({"id": "ab12"}),
        ("cron-create", Some("ab12"), "*/5 * * * *, recurring")
    )]
    #[case::one_shot(
        "CronCreate",
        json!({"cron": "55 13 27 12 *", "prompt": "SECRET-PROMPT", "recurring": false}),
        json!({"id": "cd34"}),
        ("cron-create", Some("cd34"), "55 13 27 12 *, one-shot")
    )]
    #[case::unknown_delete(
        "CronDelete",
        json!({"id": "gone"}),
        json!({"id": "gone"}),
        ("cron-delete", Some("gone"), "schedule not in the log")
    )]
    #[case::wakeup(
        "ScheduleWakeup",
        json!({"delaySeconds": 5, "prompt": "SECRET-PROMPT", "reason": "SECRET-PROMPT"}),
        json!({"clampedDelaySeconds": 60}),
        ("wakeup-schedule", None, "in 60s")
    )]
    #[case::wakeup_stop(
        "ScheduleWakeup",
        json!({"stop": true}),
        json!({}),
        ("wakeup-stop", None, "loop ended")
    )]
    fn a_scheduling_call_is_logged_without_its_prompt(
        #[case] tool: &str,
        #[case] tool_input: Value,
        #[case] response: Value,
        #[case] want: (&str, Option<&str>, &str),
    ) {
        let root = tempfile::tempdir().unwrap();

        call(root.path(), tool, &tool_input, &response);

        let found = entries(root.path());
        let got: Vec<_> = found
            .iter()
            .map(|entry| {
                (
                    entry.action.as_str(),
                    entry.target.as_deref(),
                    entry.reason.as_str(),
                )
            })
            .collect();
        assert_eq!(got, [want]);
        assert_eq!(found[0].workspace.as_deref(), Some("w"));
        assert!(!format!("{found:?}").contains("SECRET-PROMPT"));
    }

    #[test]
    fn a_delete_carries_the_schedule_of_the_job() {
        let root = tempfile::tempdir().unwrap();
        let created = json!({"cron": "0 9 * * *", "prompt": "p"});

        call(root.path(), "CronCreate", &created, &json!({"id": "ab12"}));
        call(
            root.path(),
            "CronDelete",
            &json!({"id": "ab12"}),
            &json!({}),
        );

        let found = entries(root.path());
        let deleted = found.iter().find(|entry| entry.action == "cron-delete");
        assert_eq!(deleted.unwrap().reason, "0 9 * * *, recurring");
    }

    #[rstest]
    #[case::wakeup("p1", "scheduled", "loop_wakeup", &["wakeup-fire"])]
    #[case::cron("p1", "scheduled", "schedule_wakeup", &["cron-fire"])]
    #[case::typed("p1", "human", "loop_wakeup", &[])]
    #[case::an_earlier_turn("p0", "scheduled", "loop_wakeup", &[])]
    fn a_turn_is_logged_as_fired_only_when_scheduled(
        #[case] turn: &str,
        #[case] origin: &str,
        #[case] source: &str,
        #[case] want: &[&str],
    ) {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("t.jsonl");
        let line =
            json!({"type": "user", "promptId": turn, "turnOrigin": origin, "wakeupSource": source});
        std::fs::write(&path, format!("{line}\n")).unwrap();
        let input = json!({"transcript_path": path, "prompt_id": "p1"});

        record_firing(root.path(), root.path(), "w", &input);

        let found = entries(root.path());
        let actions: Vec<_> = found.iter().map(|entry| entry.action.as_str()).collect();
        assert_eq!(actions, want);
    }
}
