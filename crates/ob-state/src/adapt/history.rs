//! History lines to a state.

use serde_json::Value;

use super::facts::Derived;
use crate::event::{CheckEvent, Event, Hook, PhaseEvent, PhaseSet};
use crate::model::{Agent, Blocker, State};
use crate::step::step;

fn text<'a>(record: &'a Value, key: &str) -> Option<&'a str> {
    record.get(key).and_then(Value::as_str)
}

fn blocker_of(tool: Option<&str>) -> Blocker {
    match tool {
        Some("AskUserQuestion") => Blocker::Question,
        Some("ExitPlanMode") => Blocker::Plan,
        Some(_) | None => Blocker::Permission,
    }
}

/// The hook's own rules (`ob-hook` state): a tool call never unblocks a blocked agent, but a finished one does.
fn hook_event(record: &Value, state: &State) -> Option<Event> {
    let blocked = matches!(state.agent, Agent::Blocked { .. });
    let tool = text(record, "tool").map(str::to_owned);

    match text(record, "event")? {
        "SessionStart" => Some(Event::Hook(Hook::SessionStart)),
        "PreToolUse" if !blocked => Some(Event::Hook(Hook::Working { action: tool })),
        "PostToolUse" if blocked => Some(Event::Hook(Hook::Resumed)),
        "UserPromptSubmit" | "PostToolUse" => Some(Event::Hook(Hook::Working { action: None })),
        "PermissionRequest" => Some(Event::Hook(Hook::Blocked {
            on: blocker_of(tool.as_deref()),
        })),
        "Stop" => Some(Event::Hook(Hook::Stopped)),
        "SessionEnd" => Some(Event::Hook(Hook::SessionEnd { unsaved: false })),
        _ => None,
    }
}

fn stage_event(record: &Value) -> Option<Event> {
    let set = match text(record, "stage")? {
        "plan" => PhaseSet::Planning,
        "implement" => PhaseSet::Implementing,
        "mob-review" => PhaseSet::MobReview,
        "pr" => PhaseSet::Shipping,
        _ => return None,
    };

    Some(Event::Phase(PhaseEvent::Set(set)))
}

/// A finished check run is a whole queue visit: queued, started, then its outcome.
fn check_events(record: &Value) -> Vec<Event> {
    let group = text(record, "group").map(str::to_owned);
    let outcome = if record.get("exit").and_then(Value::as_i64) == Some(0) {
        CheckEvent::Passed
    } else {
        CheckEvent::Failed {
            group: group.clone(),
        }
    };

    vec![
        Event::Check(CheckEvent::Queued { ahead: 0 }),
        Event::Check(CheckEvent::Started { group }),
        Event::Check(outcome),
    ]
}

fn events_of(record: &Value, state: &State) -> Vec<Event> {
    match text(record, "kind") {
        Some("hook") => hook_event(record, state).into_iter().collect(),
        Some("stage") => stage_event(record).into_iter().collect(),
        Some("check") => check_events(record),
        _ => Vec::new(),
    }
}

/// The state after `lines` (parsed history records of one workspace), oldest `at` first; a kind this build does not
/// know is skipped. A record that does not fit the state is returned in `illegal`, not applied.
#[must_use]
pub fn replay(lines: &[Value]) -> Derived {
    let mut sorted: Vec<&Value> = lines.iter().collect();
    sorted.sort_by_key(|record| record.get("at").and_then(Value::as_u64).unwrap_or(0));

    let mut state = State::default();
    let mut illegal = Vec::new();

    for record in sorted {
        let at = record.get("at").and_then(Value::as_u64).unwrap_or(0);

        for event in events_of(record, &state) {
            match step(&state, &event, at) {
                Ok(next) => state = next,
                Err(refused) => illegal.push(refused),
            }
        }
    }

    Derived { state, illegal }
}
