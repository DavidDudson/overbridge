use std::collections::BTreeMap;
use std::path::Path;

use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::refresh;

const CONFIG: &str = "repos:
  app:
    release: { start: push-tag }
";
const REPOS: &str = "[repos.app]
url = \"git@github.com:o/app.git\"
";

fn root(config: &str) -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("dir");
    std::fs::write(root.path().join("config.yml"), config).expect("config");
    std::fs::write(root.path().join("repos.toml"), REPOS).expect("repos");

    root
}

fn slugs() -> BTreeMap<String, Option<String>> {
    BTreeMap::from([("app".to_owned(), Some("o/app".to_owned()))])
}

fn reply() -> String {
    let pr = |number: u64, branch: &str, closes: Value| {
        json!({ "nodes": [{
            "number": number, "title": "t", "url": "u", "headRefName": branch, "baseRefName": "main",
            "merged": true, "mergedAt": "1970-01-01T00:00:01Z", "mergedBy": { "login": "sam" },
            "closingIssuesReferences": { "nodes": closes },
        }] })
    };

    json!({ "data": { "r0": {
        "releases": { "nodes": [] },
        "file": { "text": "version: 1\nproject-management: { name: jira, project: ENG, url: https://example.test }\n" },
        "defaultBranchRef": { "name": "main", "target": { "history": {
            "pageInfo": { "hasNextPage": false },
            "nodes": [
                { "oid": "c", "parents": { "nodes": [{ "oid": "b" }] },
                  "associatedPullRequests": pr(3, "feat/ENG-7-x", json!([])) },
                { "oid": "b", "parents": { "nodes": [{ "oid": "a" }] },
                  "associatedPullRequests": pr(2, "tidy", json!([{ "number": 9 }])) },
                { "oid": "a", "parents": { "nodes": [] }, "associatedPullRequests": pr(1, "tidy-up", json!([])) },
            ],
        } } },
    } } })
    .to_string()
}

fn stored(root: &Path) -> Value {
    let text = std::fs::read_to_string(root.join("unreleased.json")).expect("file");

    serde_json::from_str::<Value>(&text).expect("json")["repos"][0].clone()
}

#[test]
fn tickets_come_from_the_branch_by_the_repo_files_tracker_then_from_the_closed_issue() {
    let root = root(CONFIG);
    let answered = refresh(root.path(), root.path(), 1_000_000, &slugs(), |_| reply());
    let tickets: Vec<Value> = stored(root.path())["pending"]
        .as_array()
        .expect("pending")
        .iter()
        .map(|merge| json!([merge["pr"], merge["ticket"]]))
        .collect();

    assert_eq!(answered, Some(true));
    assert_eq!(json!(tickets), json!([[3, "ENG-7"], [2, "9"], [1, null]]));
}

#[test]
fn a_failed_read_keeps_no_pending_list_and_waits_five_minutes() {
    let root = root(CONFIG);
    refresh(root.path(), root.path(), 1_000_000, &slugs(), |_| reply());
    let answered = refresh(root.path(), root.path(), 1_300_000, &slugs(), |_| {
        String::new()
    });

    assert_eq!(answered, Some(false));
    assert_eq!(
        stored(root.path()),
        json!({ "repo": "app", "staleAfterMs": 604_800_000_u64 })
    );
    refresh(root.path(), root.path(), 1_599_999, &slugs(), |_| {
        panic!("still fresh")
    });
}

#[test]
fn a_repo_with_no_release_start_asks_nothing() {
    let root = root("version: 1\n");
    let answered = refresh(root.path(), root.path(), 1_000_000, &slugs(), |_| {
        panic!("nothing to read")
    });

    assert_eq!(answered, None);
}
