//! This crate's reads of `state.json`, through [`ob_proto::state_view`]. A missing file holds nothing; a
//! damaged one is an error.

use std::path::Path;

use ob_proto::state_view::{self, StateError, Workspaces};
use serde_json::Value;

/// The state under `meta`; none when there is no file.
pub(crate) fn load(meta: &Path) -> Result<Option<Value>, StateError> {
    state_view::read(std::fs::read_to_string(meta.join("state.json")))
}

/// Whether `ws` is a workspace in the state.
pub(crate) fn exists(meta: &Path, ws: &str) -> Result<bool, StateError> {
    load(meta)?.map_or(Ok(false), |state| {
        Workspaces::of(&state)?
            .record(ws)
            .map(|record| record.is_some())
    })
}

/// Every workspace of `state`, in the order written; one that is not a mapping is an error.
pub(crate) fn records(state: &Value) -> Result<Vec<state_view::Record<'_>>, StateError> {
    let all = Workspaces::of(state)?;

    all.fields()
        .keys()
        .filter_map(|name| all.record(name).transpose())
        .collect()
}

/// The repos `ws` claims, a damaged claim's included; none when there is no such workspace.
pub(crate) fn repo_names(meta: &Path, ws: &str) -> Result<Option<Vec<String>>, StateError> {
    let Some(state) = load(meta)? else {
        return Ok(None);
    };
    let Some(record) = Workspaces::of(&state)?.record(ws)? else {
        return Ok(None);
    };

    names_of(record).map(Some)
}

/// The repos `record` claims, a damaged claim's included.
pub(crate) fn names_of(record: state_view::Record<'_>) -> Result<Vec<String>, StateError> {
    record.repo_names().map_or_else(
        || record.claims().map(|_| Vec::new()),
        |names| Ok(names.into_iter().map(str::to_owned).collect()),
    )
}

/// Whether `ws` is a review workspace.
pub(crate) fn is_review(meta: &Path, ws: &str) -> Result<bool, StateError> {
    let Some(state) = load(meta)? else {
        return Ok(false);
    };

    Ok(Workspaces::of(&state)?.record(ws)?.is_some_and(|record| {
        record
            .fields()
            .get("review")
            .is_some_and(|review| !review.is_null())
    }))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::held(r#"{"workspaces":{"w":{}}}"#, Ok(true))]
    #[case::other(r#"{"workspaces":{}}"#, Ok(false))]
    #[case::record(
        r#"{"workspaces":{"w":[]}}"#,
        Err("state.json: workspaces.w is an array, not a mapping")
    )]
    fn a_workspace_exists_only_as_a_mapping(#[case] text: &str, #[case] want: Result<bool, &str>) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), text).unwrap();
        let found = exists(dir.path(), "w").map_err(|why| why.to_string());

        assert_eq!(found, want.map_err(str::to_owned));
    }

    #[rstest]
    #[case::held(r#"{"workspaces":{"w":{"repos":{"app":{},"lib":1}}}}"#, Ok(Some(vec!["app", "lib"])))]
    #[case::other(r#"{"workspaces":{}}"#, Ok(None))]
    #[case::not_json("{", Err("state.json: EOF while parsing an object at line 1 column 1"))]
    #[case::repos(
        r#"{"workspaces":{"w":{"repos":[]}}}"#,
        Err("state.json: workspaces.w.repos is an array, not a mapping")
    )]
    fn repo_names_report_a_damaged_state(
        #[case] text: &str,
        #[case] want: Result<Option<Vec<&str>>, &str>,
    ) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("state.json"), text).unwrap();
        let found = repo_names(dir.path(), "w").map_err(|why| why.to_string());
        let want = want
            .map(|names| {
                names.map(|names| names.into_iter().map(str::to_owned).collect::<Vec<_>>())
            })
            .map_err(str::to_owned);

        assert_eq!(found, want);
    }
}
