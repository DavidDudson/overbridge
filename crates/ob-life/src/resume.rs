//! `watch effect resume-interrupted`: tell a workspace whose session ended mid-turn what it was doing.
//!
//! The inbox event carries the brief; `inbox-wake` then reopens the agent on its conversation.

use ob_automation::Note;
use ob_fs::SystemPace;
use ob_fs::inbox::Once;
use ob_fs::owed::{Owed, abandoned, boot_id, settle};
use ob_inbox::push_once;
use ob_proto::state::{Task, Wait};
use ob_watch::describe_wait;
use serde_json::{Map, Value};

use crate::Ctx;
use crate::failure::Failure;
use crate::journal;
use crate::layout::ORCHESTRATION;
use crate::order::{is_removing, pid_alive};
use crate::state::read_workspace;

const QUESTION_TOOL: &str = "AskUserQuestion";

/// A list under its heading, or nothing when it is empty.
fn section(heading: &str, items: impl IntoIterator<Item = String>) -> Option<String> {
    let lines: Vec<String> = items.into_iter().map(|item| format!("- {item}")).collect();

    (!lines.is_empty()).then(|| format!("{heading}\n{}", lines.join("\n")))
}

fn stored<Item: serde::de::DeserializeOwned>(record: &Map<String, Value>, key: &str) -> Vec<Item> {
    record
        .get(key)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// What the resumed session is told.
fn brief(owed: &Owed, checks: &[String], waits: &[Wait], tasks: &[Task]) -> String {
    let asked = owed.calls.iter().any(|call| call.tool == QUESTION_TOOL);
    let calls = owed
        .calls
        .iter()
        .filter(|call| call.tool != QUESTION_TOOL)
        .map(|call| {
            call.action.as_ref().map_or_else(
                || call.tool.clone(),
                |action| format!("{} ({action})", call.tool),
            )
        });
    let intro = "Your session ended before its turn finished, and overbridge resumed it. Carry on where you \
        left off. Uncommitted work is as you left it: check `git status`.";

    [
        Some(intro.to_owned()),
        section(
            "These calls were interrupted, so their outcome is unknown. Check whether each took effect \
             before you run it again:",
            calls,
        ),
        asked.then(|| {
            "A question to the user was open. Ask it again with AskUserQuestion.".to_owned()
        }),
        section(
            "Checks queued with no result yet. A result or a `lost` notice reaches you; rerun only a lost one:",
            checks.iter().cloned(),
        ),
        section("Waits still registered:", waits.iter().map(describe_wait)),
        section(
            "Tasks still open:",
            ob_task::open(tasks)
                .into_iter()
                .map(|task| format!("{} {}", task.id, task.title)),
        ),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("\n\n")
}

/// Write the resume brief of `ws` when its agent left a turn unfinished; whether one was written.
pub(crate) fn resume_interrupted(ctx: &Ctx<'_>, ws: &str) -> Result<bool, Failure> {
    if ORCHESTRATION.contains(&ws) {
        return Ok(false);
    }
    let record = read_workspace(ctx, ws)?;
    // a paused or removed workspace is not resumed; what it owes waits for a thaw
    let held = record.get("iceboxed").is_some_and(|mark| !mark.is_null())
        || record.get("admin").is_some_and(|mark| !mark.is_null());

    if held || is_removing(&record, ctx.now_ms) {
        return Ok(false);
    }
    let meta = ctx.env.meta();
    let alive = |pid: u32| pid_alive(u64::from(pid));
    let Some(owed) = abandoned(&meta, ws, &boot_id(), &alive) else {
        return Ok(false);
    };
    let checks: Vec<String> = ob_checkq::wake::read(&meta, ws)
        .batches
        .into_iter()
        .flat_map(|batch| batch.entries)
        .filter(|entry| entry.result.is_none())
        .map(|entry| format!("{}: {}", entry.check.repo, entry.check.command))
        .collect();
    let body = brief(
        &owed,
        &checks,
        &stored(&record, "waits"),
        &stored(&record, "tasks"),
    );
    let id = format!("interrupted:{}", ctx.now_ms);
    let once = Once {
        id: &id,
        category: "interrupted",
        priority: 1,
        summary: "your session ended mid-turn",
        body: &body,
        sender: ob_inbox::Sender::Watch.key(),
    };

    if !push_once(&meta, ws, &once, &SystemPace) {
        return Err(Failure::say(format!("could not write {ws}'s inbox")));
    }
    settle(&meta, ws).map_err(|fault| Failure::say(fault.to_string()))?;
    journal(ctx).note(&Note::done(("watch", "resume"), "its session ended mid-turn").ws(ws));

    Ok(true)
}

#[cfg(test)]
mod tests {
    use ob_fs::owed::OpenCall;

    use super::*;

    #[test]
    fn the_brief_names_the_interrupted_call_the_question_and_the_queued_check() {
        let call = |tool: &str, action: Option<&str>| OpenCall {
            tool: tool.to_owned(),
            action: action.map(str::to_owned),
        };
        let owed = Owed {
            calls: vec![call("Edit", None), call("AskUserQuestion", None)],
        };

        let text = brief(&owed, &["app: just test".to_owned()], &[], &[]);

        assert!(text.contains("before you run it again:\n- Edit"));
        assert!(text.contains("Ask it again with AskUserQuestion."));
        assert!(text.contains("- app: just test"));
        assert!(!text.contains("Waits still registered"));
    }
}
