use std::collections::BTreeMap;

use ob_proto::state::State;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::refresh as refresh_with;
use ob_watch::MainRead;

fn refresh(
    meta: &std::path::Path,
    now: u64,
    state: &State,
    slugs: &BTreeMap<String, Option<String>>,
    run: impl FnMut(&str) -> String,
) -> Option<bool> {
    refresh_with(
        meta,
        now,
        state,
        slugs,
        (run, |_: &str, _: &MainRead| Vec::new()),
    )
}

fn state() -> State {
    serde_json::from_value(json!({ "version": 1, "workspaces": {
        "w1": { "repos": { "app": { "branch": "a" } } },
    } }))
    .expect("state")
}

fn slugs() -> BTreeMap<String, Option<String>> {
    BTreeMap::from([
        ("app".to_owned(), Some("o/app".to_owned())),
        ("local".to_owned(), None),
        ("idle".to_owned(), Some("o/idle".to_owned())),
    ])
}

fn reply(state: &str) -> String {
    json!({ "data": { "r0": { "defaultBranchRef": { "name": "main", "target": { "statusCheckRollup": {
        "state": state,
        "contexts": { "nodes": [] },
    } } } } } })
    .to_string()
}

fn stored(meta: &std::path::Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(meta.join("main-ci.json")).expect("file"))
        .expect("json")
}

#[test]
fn github_repos_are_stored_once_and_read_again_only_after_five_minutes() {
    let meta = tempfile::tempdir().expect("dir");

    refresh(meta.path(), 1_000_000, &state(), &slugs(), |_| {
        reply("PENDING")
    });
    refresh(meta.path(), 1_299_999, &state(), &slugs(), |_| {
        panic!("still fresh")
    });

    assert_eq!(
        stored(meta.path()),
        json!({ "at": 1_000_000, "tried": 1_000_000, "repos": [{ "repo": "app", "slug": "o/app", "state": "running", "branch": "main", "checks": [] }], "others": [], "bare": [], "moved": {} })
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

#[test]
fn a_red_main_keeps_the_time_it_broke_until_it_passes() {
    let meta = tempfile::tempdir().expect("dir");
    let mut seen = Vec::new();

    for (now, rollup) in [
        (1_000_000, "FAILURE"),
        (1_300_000, "PENDING"),
        (1_600_000, "FAILURE"),
        (1_900_000, "SUCCESS"),
    ] {
        refresh(meta.path(), now, &state(), &slugs(), |_| reply(rollup));
        seen.push(stored(meta.path())["repos"][0]["since"].as_u64());
    }

    assert_eq!(
        seen,
        [Some(1_000_000), Some(1_000_000), Some(1_000_000), None]
    );
}

#[test]
fn a_check_is_stored_with_the_jobs_it_needs() {
    let meta = tempfile::tempdir().expect("dir");
    let nodes = json!([
        { "__typename": "CheckRun", "name": "changes", "status": "COMPLETED", "conclusion": "SUCCESS" },
        { "__typename": "CheckRun", "name": "test", "status": "COMPLETED", "conclusion": "SUCCESS" },
    ]);
    let reply = json!({ "data": { "r0": { "defaultBranchRef": { "name": "main", "target": { "statusCheckRollup": {
        "state": "SUCCESS",
        "contexts": { "nodes": nodes },
    } } } } } })
    .to_string();

    refresh_with(
        meta.path(),
        1_000_000,
        &state(),
        &slugs(),
        (
            |_: &str| reply.clone(),
            |_: &str, _: &MainRead| vec![Vec::new(), vec!["changes".to_owned()]],
        ),
    );

    let row = &stored(meta.path())["repos"][0];

    assert_eq!(
        (row["checks"][0].get("needs"), &row["checks"][1]["needs"]),
        (None, &json!(["changes"]))
    );
}
