//! What a message-stream agent asks to be allowed: its row in the requests view, and the `waiting`
//! state of its workspace while it asks. Headless `claude` fires no permission hook to record it.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use ob_proto::gui::{PromptRef, RequestRow, RequestShown, RequestStatus};
use ob_request::shown::{ascii, prompt_text};
use ob_view::artifacts::drawable;
use serde_json::{Map, Value};

use crate::chat_run::Waiting;

/// A prompt waits as long as its agent does: far enough that no clock reaches it, and exact in JSON.
const NEVER: u64 = (1 << 53) - 1;

/// What a workspace that stops asking goes back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rest {
    Busy,
    /// Its agent left.
    Done,
}

/// Records that `ws` waits to allow `tool`, or that it no longer does. Only a `waiting` record is
/// taken back, so what the hooks said since stands.
pub fn mark(meta: &Path, ws: &str, tool: Option<&str>, rest: Rest) {
    let file = meta.join("agent").join(format!("{ws}.json"));
    let mut record = std::fs::read(&file)
        .ok()
        .and_then(|text| serde_json::from_slice::<Map<String, Value>>(&text).ok())
        .unwrap_or_default();
    let waiting = record.get("state").and_then(Value::as_str) == Some("waiting");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        });
    let state = match (tool, rest) {
        (Some(tool), _) => {
            record.insert("tool".to_owned(), tool.into());
            "waiting"
        }
        (None, _) if !waiting => return,
        (None, rest) => {
            record.remove("tool");
            if rest == Rest::Busy { "busy" } else { "done" }
        }
    };
    if !(waiting && state == "waiting") {
        record.insert("since".to_owned(), now.into());
    }
    record.insert("state".to_owned(), state.into());
    record.insert("at".to_owned(), now.into());
    // a lost write leaves the card as it was; the prompt itself still shows
    let _written = ob_fs::write_atomic(&file, Value::Object(record).to_string().as_bytes());
}

fn row(waiting: Waiting) -> RequestRow {
    let Waiting {
        ws,
        cwd,
        permission,
    } = waiting;
    let text = prompt_text(&permission.input);
    let cwd = ascii(&cwd.to_string_lossy());
    let tool = ascii(&permission.tool);
    let line = text
        .lines
        .first()
        .map_or_else(|| tool.clone(), |first| format!("{tool}: {first}"));
    let why = permission
        .input
        .get("description")
        .and_then(Value::as_str)
        .map(ascii);
    // as a document view draws it, so the two can be compared
    let plan = (permission.tool == "ExitPlanMode")
        .then(|| permission.input.get("plan").and_then(Value::as_str))
        .flatten()
        .map(drawable);

    RequestRow {
        id: format!("chat:{ws}:{}", permission.request),
        ws: ws.clone(),
        argv: Vec::new(),
        cwd: cwd.clone(),
        why: why.clone().unwrap_or_default(),
        tainted: false,
        taint: Vec::new(),
        created_at: 0,
        expires_at: NEVER,
        timeout_ms: None,
        status: RequestStatus::Pending,
        // a request's input never changes, so its id names what was shown
        digest: permission.request.clone(),
        kind: Some("prompt".to_owned()),
        shown: Some(RequestShown {
            handed: None,
            heading: format!("Claude asks to use {tool}:"),
            argv: text.lines,
            line,
            cwd,
            ws,
            origin: Vec::new(),
            why,
            reaches: None,
            undo: None,
            waiting: None,
            script: None,
            refusal: permission.reason.as_deref().map(ascii),
            more: text.more,
        }),
        prompt: Some(PromptRef {
            request: permission.request,
            command: text.command,
            plan,
        }),
    }
}

/// The rows of the requests view for what waits.
#[must_use]
pub fn rows(waiting: Vec<Waiting>) -> Vec<RequestRow> {
    waiting.into_iter().map(row).collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::plan("ExitPlanMode", Some("# Plan\n\tIndented."))]
    #[case::other_tool("Bash", None)]
    fn only_a_plan_approval_carries_its_plan(#[case] tool: &str, #[case] want: Option<&str>) {
        let waiting = Waiting {
            ws: "w1".to_owned(),
            cwd: "/".into(),
            permission: ob_chat::Permission {
                request: "r1".to_owned(),
                tool: tool.to_owned(),
                input: serde_json::json!({"plan":"# \u{1b}[1mPlan\r\n\tIndented."}),
                reason: None,
            },
        };

        let plan = rows(vec![waiting])
            .pop()
            .and_then(|row| row.prompt)
            .and_then(|prompt| prompt.plan);

        assert_eq!(plan.as_deref(), want);
    }

    #[rstest]
    #[case::answered(Rest::Busy, "busy")]
    #[case::agent_left(Rest::Done, "done")]
    fn a_workspace_waits_while_it_asks(#[case] rest: Rest, #[case] after: &str) {
        let meta = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(meta.path().join("agent")).expect("agent dir");
        let state = || {
            let text = std::fs::read(meta.path().join("agent/w1.json")).expect("record");

            serde_json::from_slice::<Value>(&text).expect("json")["state"].clone()
        };

        mark(meta.path(), "w1", Some("Bash"), rest);
        let asking = state();
        mark(meta.path(), "w1", None, rest);

        assert_eq!([asking, state()], ["waiting".into(), Value::from(after)]);
    }

    #[test]
    fn a_workspace_that_never_asked_is_not_rewritten() {
        let meta = tempfile::tempdir().expect("tempdir");

        mark(meta.path(), "w1", None, Rest::Done);

        assert!(!meta.path().join("agent/w1.json").exists());
    }
}
