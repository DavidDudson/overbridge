//! A review workspace holds someone else's PR, so nothing in its worktrees runs by itself: no hook, no dev shell and no
//! project settings.

use std::io::Write as _;
use std::path::Path;

use ob_proto::state_view::{self, StateError, Workspaces};
use serde_json::{Map, Value};

#[must_use]
pub fn is_review(record: &Map<String, Value>) -> bool {
    record.get("review").is_some_and(|mark| !mark.is_null())
}

/// Whether `ws` under `root` is a review workspace. A damaged state counts as one and is reported on stderr.
#[must_use]
pub fn review_workspace(root: &Path, ws: &str) -> bool {
    review_mark(root, ws).unwrap_or_else(|fault| {
        writeln!(std::io::stderr(), "overbridge: {fault}").unwrap_or_default();
        true
    })
}

/// Whether `state.json` marks `ws` as a review workspace; false when there is no file or no such workspace.
///
/// # Errors
/// The state or the workspace's record is damaged.
pub fn review_mark(root: &Path, ws: &str) -> Result<bool, StateError> {
    let path = root.join(".overbridge").join("state.json");
    let Some(state) = state_view::read(std::fs::read_to_string(path))? else {
        return Ok(false);
    };

    Ok(Workspaces::of(&state)?
        .record(ws)?
        .is_some_and(|record| is_review(record.fields())))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::{review_mark, review_workspace};

    #[rstest]
    #[case::marked(Some(r#"{"workspaces":{"w1":{"review":{"pr":1}}}}"#), true)]
    #[case::unmarked(Some(r#"{"workspaces":{"w1":{"review":null}}}"#), false)]
    #[case::unknown(Some(r#"{"workspaces":{}}"#), false)]
    #[case::no_state(None, false)]
    #[case::unreadable(Some("{"), true)]
    #[case::no_workspaces(Some("{}"), true)]
    #[case::record_not_a_mapping(Some(r#"{"workspaces":{"w1":[]}}"#), true)]
    fn only_a_mark_or_a_damaged_state_makes_a_review(
        #[case] state: Option<&str>,
        #[case] want: bool,
    ) {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".overbridge")).unwrap();
        if let Some(text) = state {
            std::fs::write(root.path().join(".overbridge/state.json"), text).unwrap();
        }

        assert_eq!(review_workspace(root.path(), "w1"), want);
    }

    #[rstest]
    #[case::syntax("{", "state.json: EOF while parsing an object at line 1 column 1")]
    #[case::record(
        r#"{"workspaces":{"w1":[]}}"#,
        "state.json: workspaces.w1 is an array, not a mapping"
    )]
    fn a_damaged_state_is_named(#[case] state: &str, #[case] want: &str) {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join(".overbridge")).unwrap();
        std::fs::write(root.path().join(".overbridge/state.json"), state).unwrap();

        let why = review_mark(root.path(), "w1").map_err(|fault| fault.to_string());

        assert_eq!(why, Err(want.to_owned()));
    }
}
