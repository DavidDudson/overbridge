//! The branch `start` puts an item on, and the workspace that already holds it .

use std::path::Path;
use std::process::Command;
use std::time::Duration;

use ob_spawn::capture;
use serde_json::{Map, Value};

use crate::order::is_removing;

/// How long a git or gh call may run: `RUN_TIMEOUT_MS` of `src/util.ts`.
const LIMIT: Duration = Duration::from_mins(15);

/// `branch.unique`: stamp a proposed branch name only on a collision (the default), on every proposal, or never.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unique {
    Collision,
    Always,
    Never,
}

impl Unique {
    /// The mode the resolved config names; the default for anything else.
    pub(crate) fn of(config: &Value) -> Self {
        match config
            .get("branch")
            .and_then(|branch| branch.get("unique"))
            .and_then(Value::as_str)
        {
            Some("always") => Self::Always,
            Some("never") => Self::Never,
            Some(_) | None => Self::Collision,
        }
    }
}

/// Whether the proposal gets a stamp: a taken plain name is never reused, since only a workspace that claims the item keeps its
/// branch.
pub(crate) const fn needs_stamp(mode: Unique, exists: bool) -> bool {
    match mode {
        Unique::Always => true,
        Unique::Collision => exists,
        Unique::Never => false,
    }
}

/// Whether the plain branch name gets a stamp; `force` is `start --unique`. The branch is looked up (through `exists`) only when it can matter: not for a name a
/// workspace already holds.
pub(crate) fn wants_stamp(
    mode: Unique,
    force: bool,
    holder: Option<&str>,
    exists: impl FnOnce() -> bool,
) -> bool {
    if force {
        return true;
    }

    holder.is_none() && needs_stamp(mode, exists())
}

/// The workspace, if any, whose claim on `repo` is the item `branch` names; a workspace being removed does not count. `id_of` is the
/// provider's `idFromBranch`: empty for a branch that names no item.
pub(crate) fn workspace_of(
    state: &Value,
    (repo, branch): (&str, &str),
    now_ms: u64,
    id_of: &dyn Fn(&str) -> String,
) -> Option<String> {
    let id = id_of(branch);
    let all = state.get("workspaces").and_then(Value::as_object)?;

    all.iter().find_map(|(ws, record)| {
        let record = record.as_object()?;
        let held = claimed_branch(record, repo)?;
        let same = held == branch || (!id.is_empty() && id_of(held) == id);

        (same && !is_removing(record, now_ms)).then(|| ws.clone())
    })
}

/// The branch `record` claims in `repo`, none for no claim or one with no branch.
fn claimed_branch<'record>(
    record: &'record Map<String, Value>,
    repo: &str,
) -> Option<&'record str> {
    record
        .get("repos")?
        .get(repo)?
        .get("branch")?
        .as_str()
        .filter(|text| !text.is_empty())
}

/// What a git read needs: where it runs and the `PATH` it finds `git` on.
pub(crate) struct Probe<'probe> {
    pub(crate) var: &'probe dyn Fn(&str) -> Option<String>,
    pub(crate) bare: &'probe Path,
}

impl Probe<'_> {
    /// `ref_name` exists in the bare clone.
    pub(crate) fn has_ref(&self, ref_name: &str) -> bool {
        let mut command = Command::new("git");

        command
            .arg("-C")
            .arg(self.bare)
            .args(["show-ref", "--verify", "--quiet", ref_name]);

        if let Some(path) = (self.var)("PATH") {
            command.env("PATH", path);
        }

        capture(&mut command, LIMIT).is_ok_and(|done| done.success)
    }

    /// `branch` exists locally or on origin.
    pub(crate) fn exists(&self, branch: &str) -> bool {
        self.has_ref(&format!("refs/remotes/origin/{branch}"))
            || self.has_ref(&format!("refs/heads/{branch}"))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::{Unique, needs_stamp, wants_stamp, workspace_of};

    #[rstest]
    #[case::free_name(Unique::Collision, false, false)]
    #[case::taken_name(Unique::Collision, true, true)]
    #[case::always(Unique::Always, false, true)]
    #[case::never(Unique::Never, true, false)]
    fn a_stamp_is_for_a_taken_name(#[case] mode: Unique, #[case] exists: bool, #[case] want: bool) {
        assert_eq!(needs_stamp(mode, exists), want);
    }

    #[test]
    fn a_held_item_keeps_its_branch() {
        let read = Cell::new(false);
        let exists = || {
            read.set(true);
            true
        };

        assert!(!wants_stamp(Unique::Collision, false, Some("w1"), exists));
        assert!(!read.get());
        assert!(wants_stamp(Unique::Collision, false, None, exists));
        assert!(wants_stamp(Unique::Collision, true, Some("w1"), exists));
    }

    fn id_of(branch: &str) -> String {
        branch
            .split('-')
            .next()
            .filter(|head| head.parse::<u64>().is_ok())
            .unwrap_or_default()
            .to_owned()
    }

    fn state() -> Value {
        json!({"workspaces": {
            "w1": {"repos": {"app": {"branch": "5-fix"}}},
            "w2": {"repos": {"app": {"branch": "6-other"}, "lib": {"branch": "7-x"}}},
            "w3": {"repos": {"app": {}}},
            "w4": {"repos": {"app": {"branch": "8-gone"}}, "removing": {"since": "2027-01-15T08:00:00.000Z"}}
        }})
    }

    #[rstest]
    #[case::same_branch("app", "5-fix", Some("w1"))]
    #[case::same_item_other_title("app", "5-fix-renamed", Some("w1"))]
    #[case::stamped_branch_is_the_same_item("app", "6-other-0abc12", Some("w2"))]
    #[case::other_repo("lib", "5-fix", None)]
    #[case::no_claim_branch("app", "task/spike", None)]
    #[case::removing_workspace_does_not_count("app", "8-gone", None)]
    fn the_holder_is_the_workspace_claiming_the_item(
        #[case] repo: &str,
        #[case] branch: &str,
        #[case] want: Option<&str>,
    ) {
        let found = workspace_of(&state(), (repo, branch), 1_800_000_000_000, &id_of);

        assert_eq!(found.as_deref(), want);
    }
}
