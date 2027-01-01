//! Golden replay of `overbridge gh` over `tests/fixtures/gh-bulk.json` (the source of truth, edited by hand): GraphQL replies parsed, and whole commands (queries sent, replies, output).

use std::sync::Mutex;
use std::time::Duration;

use crate::common::{Rig, locked, rig_with};
use ob_forge::{ClaimedPr, GhReply, GhRequest};
use ob_provider_github_run::{
    GhBulkPolicy, GhDeps, GhError, GhFailure, gh_command, parse_heads, parse_items, parse_search,
    run_gh_request,
};
use pretty_assertions::assert_eq;
use serde_json::{Map, Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../fixtures/gh-bulk.json")).unwrap_or_default()
}

fn reply_of(text: &str) -> Result<Value, String> {
    serde_json::from_str(text)
        .ok()
        .ok_or_else(|| "GitHub reply was not JSON".to_owned())
}

fn object_of<Key: ToString, Item: serde::Serialize>(
    entries: impl IntoIterator<Item = (Key, Item)>,
) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, item)| {
                (
                    key.to_string(),
                    serde_json::to_value(item).unwrap_or_default(),
                )
            })
            .collect(),
    )
}

fn parsed<Payload>(
    result: Result<ob_provider_github_run::Parsed<Payload>, String>,
    value: impl Fn(Payload) -> Value,
) -> Value {
    match result {
        Err(error) => json!({ "error": error }),
        Ok(parsed) => {
            let mut object = Map::new();
            object.insert("value".into(), value(parsed.value));
            if let Some(check) = parsed.cost {
                object.insert("cost".into(), json!(check));
            }
            if let Some(row) = parsed.remaining {
                object.insert("remaining".into(), json!(row));
            }
            if let Some(row) = parsed.reset_at {
                object.insert("resetAt".into(), json!(row));
            }
            json!({ "ok": Value::Object(object) })
        }
    }
}

#[test]
fn parsers_match_the_typescript_ones() {
    let fixture_set = fixtures();
    for case in fixture_set["parse"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let repo = case["repo"].as_str().unwrap();
        let reply = reply_of(case["reply"].as_str().unwrap());
        let got = match (case["fn"].as_str().unwrap(), reply) {
            (_, Err(err)) => json!({ "error": err }),
            ("items", Ok(reply)) => {
                let numbers: Vec<u64> = case["numbers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|number| number.as_u64().unwrap())
                    .collect();
                parsed(parse_items(&reply, repo, &numbers), object_of)
            }
            ("heads", Ok(reply)) => {
                let heads: Vec<String> = case["heads"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|head| head.as_str().unwrap().to_owned())
                    .collect();
                parsed(parse_heads(&reply, repo, &heads), object_of)
            }
            ("search", Ok(reply)) => parsed(
                parse_search(&reply, repo),
                |search| json!({ "total": search.total, "items": search.items }),
            ),
            (other, _) => panic!("unknown fn {other}"),
        };
        assert_eq!(got, case["expected"], "{name}");
    }
}

struct Deps {
    rig: Rig,
    repo: Option<String>,
    claimed: Option<ClaimedPr>,
    out: Mutex<Vec<String>>,
    err: Mutex<Vec<String>>,
}

impl GhDeps for Deps {
    async fn ask(&self, req: &GhRequest) -> Result<GhReply, GhFailure> {
        run_gh_request(&self.rig.bulk, req).await
    }
    fn diff(
        &self,
        repo: &str,
        number: u64,
        fresh: bool,
    ) -> impl Future<Output = Result<String, String>> + Send {
        std::future::ready(Ok(format!("diff of {repo}#{number} fresh={fresh}\n")))
    }
    fn repo(&self) -> Option<String> {
        self.repo.clone()
    }
    fn claimed(&self) -> Option<ClaimedPr> {
        self.claimed.clone()
    }
    fn out(&self, text: &str) {
        locked(&self.out).push(text.to_owned());
    }
    fn err(&self, text: &str) {
        locked(&self.err).push(text.to_owned());
    }
}

#[tokio::test(start_paused = true)]
async fn commands_print_what_the_typescript_ones_print() {
    let fixture_set = fixtures();
    for case in fixture_set["cmds"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let recorded: Vec<(String, Value, String)> = case["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|case| {
                (
                    case["query"].as_str().unwrap().to_owned(),
                    case["variables"].clone(),
                    case["reply"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let answers = recorded.clone();
        let rig = rig_with(
            move |query, vars| {
                answers
                    .iter()
                    .find(|(call_query, call_vars, _)| call_query == query && call_vars == vars)
                    .map(|(_, _, reply)| serde_json::from_str(reply).unwrap())
                    .ok_or_else(|| GhError::Transport(format!("unexpected query {query} {vars}")))
            },
            GhBulkPolicy::default(),
        );
        let deps = Deps {
            rig,
            repo: case["repo"].as_str().map(str::to_owned),
            claimed: case
                .get("claimed")
                .filter(|node| node.is_object())
                .map(|node| ClaimedPr {
                    repo: node["repo"].as_str().unwrap().to_owned(),
                    pr: node["pr"].as_u64().unwrap(),
                    head: node.get("head").and_then(Value::as_str).map(str::to_owned),
                }),
            out: Mutex::default(),
            err: Mutex::default(),
        };
        let args: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|author| author.as_str().unwrap().to_owned())
            .collect();
        let result = gh_command(&args, &deps).await;
        match (case.get("throws"), result) {
            (Some(expected), Err(err)) => {
                assert_eq!(Value::String(err.to_string()), *expected, "{name}: message");
            }
            (None, Ok(code)) => assert_eq!(json!(code), case["exit"], "{name}: exit"),
            (expected, reply) => panic!("{name}: expected throws={expected:?}, got {reply:?}"),
        }
        assert_eq!(json!(*locked(&deps.out)), case["out"], "{name}: stdout");
        assert_eq!(json!(*locked(&deps.err)), case["err"], "{name}: stderr");
        let mut sent: Vec<String> = locked(&deps.rig.fake.calls)
            .iter()
            .map(|call| call.0.clone())
            .collect();
        let mut want: Vec<String> = recorded.iter().map(|call| call.0.clone()).collect();
        sent.sort();
        want.sort();
        assert_eq!(sent, want, "{name}: queries sent");
    }
    tokio::time::sleep(Duration::from_millis(1)).await;
}

async fn ran(args: &[&str], reply: Value) -> (i32, String, Vec<Value>) {
    let rig = rig_with(
        move |_, _| {
            serde_json::from_value(reply.clone()).map_err(|err| GhError::Transport(err.to_string()))
        },
        GhBulkPolicy::default(),
    );
    let deps = Deps {
        rig,
        repo: Some("acme/app".to_owned()),
        claimed: None,
        out: Mutex::default(),
        err: Mutex::default(),
    };
    let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let code = gh_command(&args, &deps).await.unwrap_or(-1);
    let out = locked(&deps.out).concat();
    let sent = locked(&deps.rig.fake.calls)
        .iter()
        .map(|call| call.1.clone())
        .collect();
    (code, out, sent)
}

fn issue(extra: Value) -> Value {
    let mut node = json!({
        "__typename": "Issue", "number": 7, "title": "t", "state": "OPEN", "url": "u",
        "repository": { "nameWithOwner": "acme/app" },
        "assignees": { "nodes": [{ "login": "kim" }] },
        "milestone": { "title": "v2" },
    });
    if let (Some(base), Value::Object(more)) = (node.as_object_mut(), extra) {
        base.extend(more);
    }
    node
}

#[tokio::test(start_paused = true)]
async fn issues_with_comments_prints_them_under_the_item() {
    let node = issue(json!({ "comments": { "totalCount": 2, "nodes": [
        { "body": "second", "createdAt": "2026-01-02T00:00:00Z", "author": { "login": "kim" } },
    ] } }));
    let reply = json!({ "data": { "repository": { "i7": node } } });

    let (code, out, _) = ran(&["issues", "7", "--comments"], reply).await;

    assert_eq!(code, 0);
    assert_eq!(
        out,
        "#7 issue OPEN \"t\" u  (live)\n2 comments, showing the newest 1\n--- kim 2026-01-02T00:00:00Z\nsecond\n"
    );
}

#[tokio::test(start_paused = true)]
async fn a_pr_with_comments_prints_its_body_and_comments() {
    let node = json!({
        "__typename": "PullRequest", "number": 7, "title": "t", "state": "OPEN", "url": "u",
        "headRefName": "f", "body": "why",
        "repository": { "nameWithOwner": "acme/app" },
        "comments": { "totalCount": 1, "nodes": [
            { "body": "ok", "createdAt": "2026-01-02T00:00:00Z", "author": { "login": "kim" } },
        ] },
    });
    let reply = json!({ "data": { "repository": { "i7": node } } });

    let (code, out, _) = ran(&["issues", "7", "--body", "--comments"], reply).await;

    assert_eq!(code, 0);
    assert!(
        out.ends_with("why\n--- kim 2026-01-02T00:00:00Z\nok\n"),
        "{out}"
    );
}

#[tokio::test(start_paused = true)]
async fn diff_prints_the_named_prs_diff_as_read() {
    let (code, out, sent) = ran(&["diff", "#7", "--fresh"], json!({})).await;

    assert_eq!(
        (code, out.as_str(), sent.len()),
        (0, "diff of acme/app#7 fresh=true\n", 0)
    );
}

#[tokio::test(start_paused = true)]
async fn issues_text_prints_the_asked_body_assignees_and_milestone() {
    let node = issue(json!({ "body": "why" }));
    let reply = json!({ "data": { "repository": { "i7": node } } });

    let (code, out, _) = ran(
        &["issues", "7", "--fields", "body,assignees,milestone"],
        reply,
    )
    .await;

    assert_eq!(code, 0);
    assert_eq!(
        out,
        "#7 issue OPEN \"t\" u  (live)\nassignees: kim\nmilestone: v2\nwhy\n"
    );
}

#[tokio::test(start_paused = true)]
async fn list_filters_by_state_label_and_assignee() {
    let reply = json!({ "data": { "search": { "issueCount": 1, "nodes": [issue(json!({}))] } } });

    let (code, out, sent) = ran(
        &[
            "list",
            "--state",
            "closed",
            "--label",
            "good first",
            "--assignee",
            "@me",
            "--json",
            "--fields",
            "number,assignees,milestone",
        ],
        reply,
    )
    .await;

    assert_eq!(code, 0);
    assert_eq!(
        sent,
        [
            json!({ "q": "repo:acme/app is:issue is:closed label:\"good first\" assignee:\"@me\" sort:updated-desc" })
        ]
    );
    assert_eq!(
        out,
        "[{\"number\":7,\"assignees\":[\"kim\"],\"milestone\":\"v2\",\"repo\":\"acme/app\"}]\n"
    );
}

#[tokio::test(start_paused = true)]
async fn issues_prints_parent_sub_issues_and_blockers() {
    let node = issue(json!({
        "parent": { "number": 1, "title": "epic", "state": "OPEN", "repository": { "nameWithOwner": "acme/app" } },
        "subIssues": { "nodes": [
            { "number": 8, "title": "slice", "state": "CLOSED", "repository": { "nameWithOwner": "acme/app" } },
        ] },
        "blockedBy": { "nodes": [
            { "number": 3, "title": "schema", "state": "OPEN", "repository": { "nameWithOwner": "acme/lib" } },
        ] },
    }));
    let reply = json!({ "data": { "repository": { "i7": node } } });

    let (code, out, _) = ran(&["issues", "7"], reply).await;

    assert_eq!(code, 0);
    assert_eq!(
        out,
        "#7 issue OPEN \"t\" u  (live)\nparent: #1 OPEN \"epic\"\nsub-issue: #8 CLOSED \"slice\"\nblocked by: acme/lib#3 OPEN \"schema\"\n"
    );
}

#[tokio::test(start_paused = true)]
async fn prs_base_narrows_a_search() {
    let reply = json!({ "data": { "search": { "issueCount": 0, "nodes": [] } } });

    let (code, _, sent) = ran(&["prs", "--base", "feat/a"], reply).await;

    assert_eq!(code, 0);
    assert_eq!(
        sent,
        [json!({ "q": "repo:acme/app is:pr is:open base:\"feat/a\"" })]
    );
}

#[tokio::test(start_paused = true)]
async fn prs_base_drops_a_head_match_on_another_base() {
    let pr = |number: u64, base: &str| {
        json!({ "__typename": "PullRequest", "number": number, "title": "t", "state": "OPEN", "url": "u",
            "headRefName": "x", "baseRefName": base })
    };
    let reply = json!({ "data": { "repository": { "h0": { "nodes": [pr(4, "main"), pr(5, "feat/a")] } } } });

    let (code, out, _) = ran(
        &[
            "prs", "--head", "x", "--base", "feat/a", "--json", "--fields", "number",
        ],
        reply,
    )
    .await;

    assert_eq!(code, 0);
    assert_eq!(out, "[{\"number\":5,\"repo\":\"acme/app\"}]\n");
}

#[tokio::test(start_paused = true)]
async fn a_named_write_drops_the_held_issue_lists() {
    let reply = json!({ "data": { "search": { "issueCount": 0, "nodes": [] } } });
    let rig = rig_with(
        move |_, _| {
            serde_json::from_value(reply.clone()).map_err(|err| GhError::Transport(err.to_string()))
        },
        GhBulkPolicy::default(),
    );
    let deps = Deps {
        rig,
        repo: Some("acme/app".to_owned()),
        claimed: None,
        out: Mutex::default(),
        err: Mutex::default(),
    };
    let args = ["list".to_owned()];

    gh_command(&args, &deps).await.unwrap_or(-1);
    gh_command(&args, &deps).await.unwrap_or(-1);
    let held = locked(&deps.rig.fake.calls).len();
    let touched = deps.rig.bulk.invalidate("acme/app", &[7]);
    gh_command(&args, &deps).await.unwrap_or(-1);

    assert_eq!(
        (held, touched, locked(&deps.rig.fake.calls).len()),
        (1, 1, 2)
    );
}
