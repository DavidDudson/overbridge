//! The orchestrator's model and effort picked at run time: `orchestrator` in `state.json`, over `agentRoles.orchestrator`.

use std::collections::BTreeMap;
use std::path::Path;

use ob_fs::{LockPolicy, SystemPace, UpdateError, update_json};
use ob_proto::state::AgentLaunch;
use ob_proto::state_view::{self, StateError, describe};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::failure::Failure;

const KEY: &str = "orchestrator";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Chosen {
    /// None: the configured role alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<AgentLaunch>,
    /// What `launch` replaced, kept until the restart on it has held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<Box<Self>>,
    /// Why the last change was undone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Chosen {
    #[must_use]
    pub fn own(&self) -> AgentLaunch {
        self.launch
            .clone()
            .unwrap_or_else(|| ob_ws::launch_of(BTreeMap::new(), Vec::new()))
    }

    /// `launch` in place of this one, which is kept to fall back on.
    #[must_use]
    pub fn replaced_by(self, launch: Option<AgentLaunch>) -> Self {
        let previous = Self {
            launch: self.launch,
            ..Self::default()
        };

        Self {
            launch,
            previous: Some(Box::new(previous)),
            error: None,
        }
    }

    /// `launch` in place of one that never ran, so the fallback stays the one before both.
    #[must_use]
    pub fn replaced_while_waiting(self, launch: Option<AgentLaunch>) -> Self {
        Self {
            launch,
            previous: self.previous,
            error: None,
        }
    }

    /// The one before, saying `why`; none when there is nothing to fall back on.
    #[must_use]
    pub fn reverted(self, why: &str) -> Option<Self> {
        self.previous.map(|previous| Self {
            error: Some(why.to_owned()),
            ..*previous
        })
    }
}

fn of_state(state: &Value) -> Chosen {
    state
        .get(KEY)
        .and_then(|found| Chosen::deserialize(found).ok())
        .unwrap_or_default()
}

/// The choice `state` stores.
fn stored(state: &Value) -> Result<Chosen, String> {
    if !state.is_object() {
        return Err(StateError::Root(describe(Some(state))).to_string());
    }

    state.get(KEY).map_or_else(
        || Ok(Chosen::default()),
        |found| Chosen::deserialize(found).map_err(|fault| format!("state.json: {KEY}: {fault}")),
    )
}

/// The stored choice under the metadata folder `meta`; the default when there is none. A damaged state gives the
/// default with why in `error`.
#[must_use]
pub fn chosen_orchestrator(meta: &Path) -> Chosen {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))
        .map_err(|fault| fault.to_string())
        .and_then(|state| state.as_ref().map_or_else(|| Ok(Chosen::default()), stored))
        .unwrap_or_else(|why| Chosen {
            error: Some(why),
            ..Chosen::default()
        })
}

/// Replaces the stored choice with what `change` makes of it, under the state lock; none writes nothing new.
///
/// Returns whether it changed.
///
/// # Errors
/// The state cannot be locked, read or written.
pub fn change_orchestrator(
    meta: &Path,
    change: impl FnOnce(Chosen) -> Option<Chosen>,
) -> Result<bool, Failure> {
    update_json(
        &meta.join("state.json"),
        (&meta.join("state.lock"), LockPolicy::default()),
        &SystemPace,
        || json!({"version": 1, "workspaces": {}}),
        |state: &mut Value| {
            let next = change(of_state(state));
            let changed = next.is_some();
            if let (Some(next), Some(fields)) = (next, state.as_object_mut()) {
                fields.insert(KEY.to_owned(), serde_json::to_value(next)?);
            }

            Ok::<_, serde_json::Error>(changed)
        },
    )
    .map_err(|fault: UpdateError<serde_json::Error>| Failure::say(fault.to_string()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn on(model: &str) -> AgentLaunch {
        ob_ws::launch_of(
            BTreeMap::new(),
            vec!["--model".to_owned(), model.to_owned()],
        )
    }

    #[rstest]
    #[case::syntax("{", "state.json: EOF while parsing an object at line 1 column 1")]
    #[case::root("[]", "state.json: expected a mapping, got an array")]
    #[case::choice(
        r#"{"orchestrator":7}"#,
        "state.json: orchestrator: invalid type: integer `7`, expected struct Chosen"
    )]
    fn a_damaged_state_says_why_beside_the_default(
        #[case] state: &str,
        #[case] why: &str,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let meta = tempfile::tempdir()?;
        std::fs::write(meta.path().join("state.json"), state)?;

        let held = chosen_orchestrator(meta.path());

        assert_eq!((held.launch, held.error.as_deref()), (None, Some(why)));

        Ok(())
    }

    #[test]
    fn a_choice_that_never_ran_is_not_the_one_fallen_back_to() {
        let held = Chosen::default()
            .replaced_by(Some(on("opus")))
            .replaced_while_waiting(Some(on("haiku")));

        assert_eq!(held.reverted("why").map(|back| back.launch), Some(None));
    }

    #[test]
    fn a_change_is_stored_beside_the_workspaces_and_can_be_undone_once()
    -> Result<(), Box<dyn std::error::Error>> {
        let meta = tempfile::tempdir()?;
        std::fs::write(
            meta.path().join("state.json"),
            r#"{"version":1,"workspaces":{"w1":{}}}"#,
        )?;

        change_orchestrator(meta.path(), |held| Some(held.replaced_by(Some(on("opus")))))?;
        change_orchestrator(meta.path(), |held| {
            Some(held.replaced_by(Some(on("haiku"))))
        })?;
        let undone = change_orchestrator(meta.path(), |held| held.reverted("it exited"))?;
        let again = change_orchestrator(meta.path(), |held| held.reverted("again"))?;

        let held = chosen_orchestrator(meta.path());
        assert_eq!((undone, again), (true, false));
        assert_eq!(
            (held.launch, held.error.as_deref()),
            (Some(on("opus")), Some("it exited"))
        );
        let state: Value =
            serde_json::from_str(&std::fs::read_to_string(meta.path().join("state.json"))?)?;
        assert_eq!(state.pointer("/workspaces/w1"), Some(&json!({})));

        Ok(())
    }
}
