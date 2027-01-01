//! Golden replay of the full PR list read, plus its calls and retries with a scripted GitHub.
//!
//! `tests/fixtures/prlist.json` and `prlist-read.json` are the hand-edited source of truth; serialized text is
//! compared, so key order counts.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use crate::common::{Fake, Shared, locked};
use ob_forge::PrListKind;
use ob_prlist::{Listed, Reuse};
use ob_provider_github_run::{
    FullRead, GhError, MERGED_WINDOW_MS, PR_FRAGMENT, ReviewRead, carry_seen_at, detail_graphql,
    gate_rows, merged_query, read_full_rows, read_my_prs, read_reviews, review_detail_query,
    search_graphql,
};
use pretty_assertions::assert_eq;
use regress::Regex;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("../fixtures/prlist-read.json")).unwrap_or_default()
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

/// What the client would hand back for a recorded reply: a body that parses (errors and all), else the first line of the failure.
fn reply_of(reply: &Value) -> Result<Value, GhError> {
    let stdout = reply["stdout"].as_str().unwrap_or_default();
    let stderr = reply["stderr"].as_str().unwrap_or_default();
    serde_json::from_str(stdout).ok().ok_or_else(|| {
        let text = if stderr.is_empty() { stdout } else { stderr };
        GhError::Paused(text.trim().lines().next().unwrap_or("").to_owned())
    })
}

/// A GitHub that answers the search, and each detail call by its ids, from the case.
fn scripted_prs(case: &Value) -> Arc<Fake> {
    let search = case["search"].clone();
    let mut left: HashMap<String, VecDeque<Value>> = HashMap::new();
    for detail in case["details"].as_array().into_iter().flatten() {
        left.insert(
            texts(&detail["ids"]).join(","),
            detail["replies"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned()
                .collect(),
        );
    }
    let left = Mutex::new(left);
    Fake::new(move |query, vars| {
        if query.starts_with("query($ids") {
            let key = texts(&vars["ids"]).join(",");
            let next = locked(&left).get_mut(&key).and_then(VecDeque::pop_front);
            next.map_or_else(
                || Err(GhError::Paused("no scripted reply".into())),
                |row| reply_of(&row),
            )
        } else {
            reply_of(&search)
        }
    })
}

fn outcome(read: Result<Vec<Value>, String>) -> Value {
    match read {
        Ok(rows) => json!({ "ok": rows }),
        Err(err) => json!({ "error": err }),
    }
}

fn orgs_of(case: &Value) -> Vec<String> {
    texts(&case["orgs"])
}

#[test]
fn queries_are_the_typescript_ones() {
    let fixture_set = fixtures();
    let text = &fixture_set["text"];
    assert_eq!(PR_FRAGMENT, text["fragment"].as_str().unwrap());
    assert_eq!(detail_graphql(), text["detailQuery"].as_str().unwrap());
    assert_eq!(MERGED_WINDOW_MS, text["mergedWindowMs"].as_u64().unwrap());
    for case in text["searchQueries"].as_array().unwrap() {
        let size = usize::try_from(case["pageSize"].as_u64().unwrap()).unwrap();
        assert_eq!(search_graphql(size), case["expected"].as_str().unwrap());
    }
    for case in text["merged"].as_array().unwrap() {
        let got = merged_query(&orgs_of(case), case["now"].as_u64().unwrap());
        assert_eq!(got, case["expected"].as_str().unwrap());
    }
    assert_eq!(
        review_detail_query(),
        text["reviewDetailQuery"].as_str().unwrap()
    );
}

#[tokio::test]
async fn my_prs_are_read_as_the_typescript_code_reads_them() {
    for case in fixtures()["prs"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let fake = scripted_prs(case);
        let size = usize::try_from(case["pageSize"].as_u64().unwrap()).unwrap();
        let got = outcome(
            read_my_prs(
                (crate::bots::BOTS, &Shared(Arc::clone(&fake))),
                &orgs_of(case),
                size,
                case["now"].as_u64().unwrap(),
                false,
            )
            .await
            .map_err(String::from),
        );
        assert_eq!(got.to_string(), case["expected"].to_string(), "{name}");

        let calls = locked(&fake.calls).clone();
        let (search, details): (Vec<_>, Vec<_>) = calls
            .iter()
            .partition(|call| !call.0.starts_with("query($ids"));
        assert_eq!(search.len(), 1, "{name}: one search");
        assert_eq!(search[0].0, case["searchQuery"].as_str().unwrap(), "{name}");
        assert_eq!(search[0].1, case["searchVars"], "{name}");
        // a retry runs inside its own call, but the fixture lists it after the wave's first calls: compare only the set of calls
        let mut want: Vec<String> = case["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|call| texts(call).join(","))
            .collect();
        let mut seen: Vec<String> = details
            .iter()
            .map(|call| texts(&call.1["ids"]).join(","))
            .collect();
        want.sort();
        seen.sort();
        assert_eq!(seen, want, "{name}: detail calls");
    }
}

#[tokio::test]
async fn a_refresh_reads_only_the_prs_that_moved_or_lost_their_parent() {
    let fake = Fake::new(|query, vars| {
        Ok(if query.starts_with("query($ids") {
            let nodes: Vec<Value> = texts(&vars["ids"])
                .iter()
                .map(|id| json!({ "number": 2, "url": format!("u{id}"), "repository": { "nameWithOwner": "o/r" } }))
                .collect();
            json!({ "data": { "nodes": nodes } })
        } else {
            json!({ "data": { "search": { "nodes": [{ "id": "1" }, { "id": "2" }, { "id": "3" }] }, "recent": { "nodes": [] } } })
        })
    });
    let listed: Vec<Listed> = [("1", "u1 new"), ("2", "u2 same"), ("3", "u3 same")]
        .map(|(id, line)| Listed {
            id: id.to_owned(),
            url: format!("u{id}"),
            line: line.to_owned(),
        })
        .into();
    let old = [
        json!({ "url": "u1", "repo": "o/r" }),
        json!({ "url": "u2", "repo": "o/r", "base": "main" }),
        json!({ "url": "u3", "repo": "o/r", "base": "parent" }),
        json!({ "url": "u4", "repo": "o/r", "branch": "parent" }),
    ];

    let rows = read_full_rows(
        crate::bots::BOTS,
        &Shared(Arc::clone(&fake)),
        &FullRead {
            kind: PrListKind::Prs,
            orgs: &[],
            page_sizes: &[10],
            login: None,
            old_rows: &old,
            listed: &listed,
            signature: Some("u1 old\nu2 same\nu3 same"),
            now: 0,
            forced: false,
        },
    )
    .await
    .unwrap();

    let read: Vec<Vec<String>> = locked(&fake.calls)
        .iter()
        .filter(|call| call.1.get("ids").is_some())
        .map(|call| texts(&call.1["ids"]))
        .collect();
    assert_eq!(read, [["1", "3"]]);
    let urls: Vec<&str> = rows.iter().filter_map(|row| row["url"].as_str()).collect();
    assert_eq!(urls, ["u1", "u2", "u3"]);
}

#[tokio::test]
async fn reviews_are_read_as_the_typescript_code_reads_them() {
    for case in fixtures()["reviews"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let replies: HashMap<String, Value> = case["replies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["q"].as_str().unwrap().to_owned(), row["reply"].clone()))
            .collect();
        let detail = case["detail"].clone();
        let fake = Fake::new(move |_, vars| {
            let scripted = match vars.get("ids") {
                Some(_) => Some(&detail),
                None => replies.get(vars["q"].as_str().unwrap()),
            };
            scripted.map_or_else(
                || Err(GhError::Paused("no scripted reply".into())),
                reply_of,
            )
        });
        let sizes: Vec<usize> = case["pageSizes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|size| usize::try_from(size.as_u64().unwrap()).unwrap())
            .collect();
        let got = outcome(
            read_reviews(
                crate::bots::BOTS,
                &Shared(Arc::clone(&fake)),
                ReviewRead {
                    orgs: &orgs_of(case),
                    page_sizes: &sizes,
                    login: case["login"].as_str().unwrap(),
                    forced: false,
                },
                Reuse {
                    kept: Vec::new(),
                    ids: texts(&case["ids"]),
                },
            )
            .await
            .map_err(String::from),
        );
        assert_eq!(got.to_string(), case["expected"].to_string(), "{name}");

        let (details, searches): (Vec<_>, Vec<_>) = locked(&fake.calls)
            .clone()
            .into_iter()
            .partition(|call| call.1.get("ids").is_some());
        let seen: Vec<Value> = searches
            .iter()
            .map(|call| json!({ "q": call.1["q"], "query": call.0 }))
            .collect();
        assert_eq!(Value::Array(seen), case["calls"], "{name}: searches");
        assert_eq!(details.len(), 1, "{name}: one detail read");
        assert_eq!(details[0].1["ids"], case["ids"], "{name}: by id");
    }
}

#[test]
fn gates_apply_as_the_typescript_code_applies_them() {
    let fixture_set = fixtures();
    let gates = &fixture_set["gates"];
    let patterns: HashMap<String, String> = gates["gates"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(key, value)| (key.clone(), value.as_str().unwrap().to_owned()))
        .collect();
    let rows = gates["rows"].as_array().unwrap();
    let got = gate_rows(rows, |slug| {
        patterns
            .get(slug)
            .and_then(|pattern| Regex::new(pattern).ok())
    });
    assert_eq!(Value::Array(got).to_string(), gates["expected"].to_string());
    let none = gate_rows(rows, |_| None);
    assert_eq!(Value::Array(none).to_string(), gates["noGates"].to_string());
}

#[test]
fn first_sightings_carry_as_the_typescript_code_carries_them() {
    let fixture_set = fixtures();
    let text = &fixture_set["seen"];
    let got = carry_seen_at(
        text["rows"].as_array().unwrap(),
        text["previous"].as_array().unwrap(),
        text["now"].as_str().unwrap(),
    );
    assert_eq!(Value::Array(got).to_string(), text["expected"].to_string());
}

#[tokio::test]
async fn the_full_read_carries_what_the_user_saw() {
    let fixture_set = fixtures();
    let case = &fixture_set["prs"][0];
    let fake = scripted_prs(case);
    let old =
        [json!({ "url": "https://github.com/o/r/pull/2", "seenAt": "2026-03-01T00:00:00.000Z" })];
    let req = FullRead {
        kind: PrListKind::Prs,
        orgs: &[],
        page_sizes: &[100],
        login: None,
        old_rows: &old,
        listed: &[],
        signature: None,
        now: 1_773_145_815_250,
        forced: true,
    };
    let rows = read_full_rows(crate::bots::BOTS, &Shared(Arc::clone(&fake)), &req)
        .await
        .unwrap();
    let seen: Vec<&str> = rows
        .iter()
        .map(|row| row["seenAt"].as_str().unwrap())
        .collect();
    assert_eq!(
        seen,
        [
            "2026-03-10T12:30:15.250Z",
            "2026-03-01T00:00:00.000Z",
            "2026-03-10T12:30:15.250Z",
            "2026-03-10T12:30:15.250Z"
        ]
    );
    assert!(
        locked(&fake.calls).iter().all(|call| call.2),
        "a forced read forces each call"
    );
}

#[tokio::test]
async fn the_reviews_read_needs_a_login() {
    let fake = Fake::new(|_, _| Err(GhError::Paused("never asked".into())));
    let req = FullRead {
        kind: PrListKind::Reviews,
        orgs: &[],
        page_sizes: &[],
        login: None,
        old_rows: &[],
        listed: &[],
        signature: None,
        now: 0,
        forced: false,
    };
    let err = read_full_rows(crate::bots::BOTS, &Shared(Arc::clone(&fake)), &req)
        .await
        .unwrap_err();
    assert_eq!(err.to_string(), "the reviews list needs your login");
    assert_eq!(fake.count(), 0);
}
