//! A review workspace holds someone else's PR, so nothing in its worktrees runs by itself: no hook, no dev shell and no
//! project settings.

use std::path::Path;

use serde_json::{Map, Value};

#[must_use]
pub fn is_review(record: &Map<String, Value>) -> bool {
    record.get("review").is_some_and(|mark| !mark.is_null())
}

/// Whether `ws` under `root` is a review workspace. A state file that cannot be read counts as one.
#[must_use]
pub fn review_workspace(root: &Path, ws: &str) -> bool {
    ob_fs::read_json::<Value>(&root.join(".overbridge").join("state.json")).map_or(true, |state| {
        state
            .as_ref()
            .and_then(|state| state.get("workspaces")?.get(ws)?.as_object())
            .is_some_and(is_review)
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::review_workspace;

    #[rstest]
    #[case::marked(Some(r#"{"workspaces":{"w1":{"review":{"pr":1}}}}"#), true)]
    #[case::unmarked(Some(r#"{"workspaces":{"w1":{"review":null}}}"#), false)]
    #[case::unknown(Some(r#"{"workspaces":{}}"#), false)]
    #[case::no_state(None, false)]
    #[case::unreadable(Some("{"), true)]
    fn only_a_mark_or_an_unreadable_state_makes_a_review(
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
}
