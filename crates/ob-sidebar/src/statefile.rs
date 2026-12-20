//! The state file as a pane reads it (`tryReadState` of `src/state.ts`).

use serde_json::{Value, json};

use crate::topcache::{FileText, describe};

/// The state file's name, which the faults lead with.
const STATE_FILE: &str = "state.json";

/// What the state file said: the state to use, and why the file could not be used when it fell back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDoc {
    pub state: Value,
    pub fault: Option<String>,
}

/// The state of a root with no workspaces.
fn empty_state() -> Value {
    json!({ "version": 1, "workspaces": {} })
}

/// The state file as a pane that must keep running reads it.
///
/// A missing file gives the empty state, an unreadable or misshapen one the empty state plus why. Writers read strictly, so a file a pane
/// cannot parse is never overwritten.
#[must_use]
pub fn try_read_state(file: &FileText) -> StateDoc {
    let fell_back = |fault: String| StateDoc {
        state: empty_state(),
        fault: Some(format!("{STATE_FILE}: {fault}")),
    };
    let text = match file {
        FileText::Missing => {
            return StateDoc {
                state: empty_state(),
                fault: None,
            };
        }
        FileText::Unreadable(why) => return fell_back(why.clone()),
        FileText::Text(text) => text,
    };
    let state: Value = match serde_json::from_str(text) {
        Ok(state) => state,
        Err(why) => return fell_back(why.to_string()),
    };
    let Some(map) = state.as_object() else {
        return fell_back(format!(
            "expected a mapping, got {}",
            describe(Some(&state))
        ));
    };

    if !map.get("workspaces").is_some_and(Value::is_object) {
        return fell_back(format!(
            "workspaces is {}, not a mapping",
            describe(map.get("workspaces"))
        ));
    }

    StateDoc { state, fault: None }
}
