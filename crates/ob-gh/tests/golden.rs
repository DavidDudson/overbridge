//! The Rust port must answer what the TypeScript `overbridge gh` answers. The fixtures are recorded from the TS code by
//! `bun tools/record-gh-bulk-fixtures.ts`: GraphQL replies parsed, and whole commands (queries sent, replies, output).
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test code: a panic is the failure"
)]

mod common;

use std::sync::Mutex;
use std::time::Duration;

use common::{Rig, rig_with};
use ob_gh::{
    ClaimedPr, GhBulkPolicy, GhDeps, GhError, GhReply, GhRequest, gh_command, parse_heads,
    parse_items, parse_search, run_gh_request,
};
use pretty_assertions::assert_eq;
use serde_json::{Map, Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/gh-bulk.json")).unwrap()
}

fn reply_of(text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|_| "GitHub reply was not JSON".to_owned())
}

fn parsed<T>(p: Result<ob_gh::Parsed<T>, String>, value: impl Fn(T) -> Value) -> Value {
    match p {
        Err(error) => json!({ "error": error }),
        Ok(p) => {
            let mut o = Map::new();
            o.insert("value".into(), value(p.value));
            if let Some(c) = p.cost {
                o.insert("cost".into(), json!(c));
            }
            if let Some(r) = p.remaining {
                o.insert("remaining".into(), json!(r));
            }
            if let Some(r) = p.reset_at {
                o.insert("resetAt".into(), json!(r));
            }
            json!({ "ok": Value::Object(o) })
        }
    }
}

#[test]
fn parsers_match_the_typescript_ones() {
    let f = fixtures();
    for case in f["parse"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let repo = case["repo"].as_str().unwrap();
        let reply = reply_of(case["reply"].as_str().unwrap());
        let got = match (case["fn"].as_str().unwrap(), reply) {
            (_, Err(e)) => json!({ "error": e }),
            ("items", Ok(r)) => {
                let numbers: Vec<u64> = case["numbers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|n| n.as_u64().unwrap())
                    .collect();
                parsed(parse_items(&r, repo, &numbers), |v| {
                    Value::Object(
                        v.into_iter()
                            .map(|(n, i)| (n.to_string(), serde_json::to_value(i).unwrap()))
                            .collect(),
                    )
                })
            }
            ("heads", Ok(r)) => {
                let heads: Vec<String> = case["heads"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|h| h.as_str().unwrap().to_owned())
                    .collect();
                parsed(parse_heads(&r, repo, &heads), |v| {
                    Value::Object(
                        v.into_iter()
                            .map(|(h, i)| (h, serde_json::to_value(i).unwrap()))
                            .collect(),
                    )
                })
            }
            ("search", Ok(r)) => parsed(
                parse_search(&r, repo),
                |s| json!({ "total": s.total, "items": s.items }),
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
    async fn ask(&self, req: &GhRequest) -> Result<GhReply, String> {
        run_gh_request(&self.rig.bulk, req).await
    }
    fn repo(&self) -> Option<String> {
        self.repo.clone()
    }
    fn claimed(&self) -> Option<ClaimedPr> {
        self.claimed.clone()
    }
    fn out(&self, text: &str) {
        self.out.lock().unwrap().push(text.to_owned());
    }
    fn err(&self, text: &str) {
        self.err.lock().unwrap().push(text.to_owned());
    }
}

#[tokio::test(start_paused = true)]
async fn commands_print_what_the_typescript_ones_print() {
    let f = fixtures();
    for case in f["cmds"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let recorded: Vec<(String, Value, String)> = case["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                (
                    c["query"].as_str().unwrap().to_owned(),
                    c["variables"].clone(),
                    c["reply"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        let answers = recorded.clone();
        let rig = rig_with(
            move |query, vars| {
                answers
                    .iter()
                    .find(|(q, v, _)| q == query && v == vars)
                    .map(|(_, _, r)| serde_json::from_str(r).unwrap())
                    .ok_or_else(|| GhError::Transport(format!("unexpected query {query} {vars}")))
            },
            GhBulkPolicy::default(),
        );
        let deps = Deps {
            rig,
            repo: case["repo"].as_str().map(str::to_owned),
            claimed: case
                .get("claimed")
                .filter(|c| c.is_object())
                .map(|c| ClaimedPr {
                    repo: c["repo"].as_str().unwrap().to_owned(),
                    pr: c["pr"].as_u64().unwrap(),
                    head: c.get("head").and_then(Value::as_str).map(str::to_owned),
                }),
            out: Mutex::default(),
            err: Mutex::default(),
        };
        let args: Vec<String> = case["args"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a.as_str().unwrap().to_owned())
            .collect();
        let result = gh_command(&args, &deps).await;
        match (case.get("throws"), result) {
            (Some(t), Err(e)) => assert_eq!(Value::String(e), *t, "{name}: message"),
            (None, Ok(code)) => assert_eq!(json!(code), case["exit"], "{name}: exit"),
            (t, r) => panic!("{name}: expected throws={t:?}, got {r:?}"),
        }
        assert_eq!(
            json!(*deps.out.lock().unwrap()),
            case["out"],
            "{name}: stdout"
        );
        assert_eq!(
            json!(*deps.err.lock().unwrap()),
            case["err"],
            "{name}: stderr"
        );
        let mut sent: Vec<String> = deps
            .rig
            .fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|c| c.0.clone())
            .collect();
        let mut want: Vec<String> = recorded.iter().map(|c| c.0.clone()).collect();
        sent.sort();
        want.sort();
        assert_eq!(sent, want, "{name}: queries sent");
    }
    tokio::time::sleep(Duration::from_millis(1)).await;
}
