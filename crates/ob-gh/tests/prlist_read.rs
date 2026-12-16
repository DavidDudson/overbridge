//! Golden replay of the full PR list read over `tests/fixtures/prlist.json` and `prlist-read.json` (the source of truth, edited by hand; compared as serialized text so key order counts), plus the read's calls and retries with a scripted GitHub.
#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unused_async_trait_impl,
    reason = "test code: a panic is the failure"
)]

mod common;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use common::{Fake, Shared};
use ob_gh::{
    FullRead, GhError, MERGED_WINDOW_MS, PR_FRAGMENT, PrListKind, carry_seen_at, detail_graphql,
    gate_rows, merged_query, read_full_rows, read_my_prs, read_reviews, review_query,
    search_graphql,
};
use pretty_assertions::assert_eq;
use regex::Regex;
use serde_json::{Value, json};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/prlist-read.json")).unwrap()
}

fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|text| text.as_str().unwrap().to_owned())
        .collect()
}

/// What the client would hand back for a recorded reply: a body that parses (errors and all), else the first line of the failure.
fn reply_of(reply: &Value) -> Result<Value, GhError> {
    let stdout = reply["stdout"].as_str().unwrap();
    let stderr = reply["stderr"].as_str().unwrap();
    serde_json::from_str(stdout).ok().ok_or_else(|| {
        let text = if stderr.is_empty() { stdout } else { stderr };
        GhError::Paused(text.trim().lines().next().unwrap_or("").to_owned())
    })
}

/// A GitHub that answers the search, and each detail call by its ids, from the case.
fn scripted_prs(case: &Value) -> Arc<Fake> {
    let search = case["search"].clone();
    let mut left: HashMap<String, VecDeque<Value>> = HashMap::new();
    for detail in case["details"].as_array().unwrap() {
        left.insert(
            texts(&detail["ids"]).join(","),
            detail["replies"]
                .as_array()
                .unwrap()
                .iter()
                .cloned()
                .collect(),
        );
    }
    let left = Mutex::new(left);
    Fake::new(move |query, vars| {
        if query.starts_with("query($ids") {
            let key = texts(&vars["ids"]).join(",");
            let next = left
                .lock()
                .unwrap()
                .get_mut(&key)
                .and_then(VecDeque::pop_front);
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
    for case in text["reviewQueries"].as_array().unwrap() {
        let size = usize::try_from(case["pageSize"].as_u64().unwrap()).unwrap();
        assert_eq!(review_query(size), case["expected"].as_str().unwrap());
    }
}

#[tokio::test]
async fn my_prs_are_read_as_the_typescript_code_reads_them() {
    for case in fixtures()["prs"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let fake = scripted_prs(case);
        let size = usize::try_from(case["pageSize"].as_u64().unwrap()).unwrap();
        let got = outcome(
            read_my_prs(
                &Shared(Arc::clone(&fake)),
                &orgs_of(case),
                size,
                case["now"].as_u64().unwrap(),
                false,
            )
            .await,
        );
        assert_eq!(got.to_string(), case["expected"].to_string(), "{name}");

        let calls = fake.calls.lock().unwrap().clone();
        let (search, details): (Vec<_>, Vec<_>) = calls
            .iter()
            .partition(|call| !call.0.starts_with("query($ids"));
        assert_eq!(search.len(), 1, "{name}: one search");
        assert_eq!(search[0].0, case["searchQuery"].as_str().unwrap(), "{name}");
        assert_eq!(search[0].1, case["searchVars"], "{name}");
        // a retry runs inside its own call here and after the wave's first calls in TypeScript, so only the set of calls is compared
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
async fn reviews_are_read_as_the_typescript_code_reads_them() {
    for case in fixtures()["reviews"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let replies: HashMap<String, Value> = case["replies"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| (row["q"].as_str().unwrap().to_owned(), row["reply"].clone()))
            .collect();
        let fake = Fake::new(
            move |_, vars| match replies.get(vars["q"].as_str().unwrap()) {
                Some(read) => reply_of(read),
                None => Err(GhError::Paused("no scripted reply".into())),
            },
        );
        let sizes: Vec<usize> = case["pageSizes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|size| usize::try_from(size.as_u64().unwrap()).unwrap())
            .collect();
        let got = outcome(
            read_reviews(
                &Shared(Arc::clone(&fake)),
                &orgs_of(case),
                &sizes,
                case["login"].as_str().unwrap(),
                false,
            )
            .await,
        );
        assert_eq!(got.to_string(), case["expected"].to_string(), "{name}");

        let seen: Vec<Value> = fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .map(|call| json!({ "q": call.1["q"], "query": call.0 }))
            .collect();
        assert_eq!(Value::Array(seen), case["calls"], "{name}: searches");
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
        now: 1_773_145_815_250,
        forced: true,
    };
    let rows = read_full_rows(&Shared(Arc::clone(&fake)), &req)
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
        fake.calls.lock().unwrap().iter().all(|call| call.2),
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
        now: 0,
        forced: false,
    };
    let err = read_full_rows(&Shared(Arc::clone(&fake)), &req)
        .await
        .unwrap_err();
    assert_eq!(err, "the reviews list needs your login");
    assert_eq!(fake.count(), 0);
}
