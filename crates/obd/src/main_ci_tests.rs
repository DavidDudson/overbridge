use std::collections::BTreeMap;

use ob_proto::state::State;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::refresh;

fn state() -> State {
    serde_json::from_value(json!({ "version": 1, "workspaces": {
        "w1": { "repos": { "app": { "branch": "a" }, "gone": { "branch": "b" } } },
        "w2": { "repos": { "app": { "branch": "c" } } },
    } }))
    .expect("state")
}

fn slugs() -> BTreeMap<String, Option<String>> {
    BTreeMap::from([("app".to_owned(), Some("o/app".to_owned()))])
}

fn reply() -> String {
    json!({ "data": { "r0": { "defaultBranchRef": { "name": "main", "target": { "statusCheckRollup": {
        "state": "PENDING",
        "contexts": { "nodes": [] },
    } } } } } })
    .to_string()
}

fn stored(meta: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(meta.join("main-ci.json")).expect("file"))
        .expect("json")
}

#[test]
fn claimed_repos_are_stored_once_and_read_again_only_after_five_minutes() {
    let meta = tempfile::tempdir().expect("dir");

    refresh(meta.path(), 1_000_000, &state(), &slugs(), |_| reply());
    refresh(meta.path(), 1_299_999, &state(), &slugs(), |_| {
        panic!("still fresh")
    });

    assert_eq!(
        stored(meta.path()),
        json!({ "at": 1_000_000, "tried": 1_000_000, "repos": [{ "repo": "app", "state": "running", "branch": "main", "checks": [] }] })
    );

    refresh(meta.path(), 1_300_000, &state(), &slugs(), |_| {
        String::new()
    });

    assert_eq!(
        stored(meta.path())["at"],
        json!(1_000_000),
        "an unreadable reply keeps the last read"
    );

    refresh(meta.path(), 1_599_999, &state(), &slugs(), |_| {
        panic!("a failed read waits too")
    });
}
