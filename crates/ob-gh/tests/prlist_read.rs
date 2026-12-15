//! The full read of the PR lists: rows built as the TypeScript code builds them (fixtures recorded by
//! `bun tools/record-prlist-fixtures.ts`, compared as serialized text so key order counts), and the read's calls and retries with a scripted GitHub.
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

fn texts(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| t.as_str().unwrap().to_owned())
        .collect()
}

/// What the client would hand back for a recorded reply: a body that parses (errors and all), else the first line of the failure.
fn reply_of(r: &Value) -> Result<Value, GhError> {
    let stdout = r["stdout"].as_str().unwrap();
    let stderr = r["stderr"].as_str().unwrap();
    serde_json::from_str(stdout).map_err(|_| {
        let text = if stderr.is_empty() { stdout } else { stderr };
        GhError::Paused(text.trim().lines().next().unwrap_or("").to_owned())
    })
}

/// A GitHub that answers the search, and each detail call by its ids, from the case.
fn scripted_prs(case: &Value) -> Arc<Fake> {
    let search = case["search"].clone();
    let mut left: HashMap<String, VecDeque<Value>> = HashMap::new();
    for d in case["details"].as_array().unwrap() {
        left.insert(
            texts(&d["ids"]).join(","),
            d["replies"].as_array().unwrap().iter().cloned().collect(),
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
                |r| reply_of(&r),
            )
        } else {
            reply_of(&search)
        }
    })
}

fn outcome(read: Result<Vec<Value>, String>) -> Value {
    match read {
        Ok(rows) => json!({ "ok": rows }),
        Err(e) => json!({ "error": e }),
    }
}

fn orgs_of(case: &Value) -> Vec<String> {
    texts(&case["orgs"])
}

#[test]
fn queries_are_the_typescript_ones() {
    let f = fixtures();
    let t = &f["text"];
    assert_eq!(PR_FRAGMENT, t["fragment"].as_str().unwrap());
    assert_eq!(detail_graphql(), t["detailQuery"].as_str().unwrap());
    assert_eq!(MERGED_WINDOW_MS, t["mergedWindowMs"].as_u64().unwrap());
    for c in t["searchQueries"].as_array().unwrap() {
        let size = usize::try_from(c["pageSize"].as_u64().unwrap()).unwrap();
        assert_eq!(search_graphql(size), c["expected"].as_str().unwrap());
    }
    for c in t["merged"].as_array().unwrap() {
        let got = merged_query(&orgs_of(c), c["now"].as_u64().unwrap());
        assert_eq!(got, c["expected"].as_str().unwrap());
    }
    for c in t["reviewQueries"].as_array().unwrap() {
        let size = usize::try_from(c["pageSize"].as_u64().unwrap()).unwrap();
        assert_eq!(review_query(size), c["expected"].as_str().unwrap());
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
        let (search, details): (Vec<_>, Vec<_>) =
            calls.iter().partition(|c| !c.0.starts_with("query($ids"));
        assert_eq!(search.len(), 1, "{name}: one search");
        assert_eq!(search[0].0, case["searchQuery"].as_str().unwrap(), "{name}");
        assert_eq!(search[0].1, case["searchVars"], "{name}");
        // a retry runs inside its own call here and after the wave's first calls in TypeScript, so only the set of calls is compared
        let mut want: Vec<String> = case["calls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| texts(c).join(","))
            .collect();
        let mut seen: Vec<String> = details
            .iter()
            .map(|c| texts(&c.1["ids"]).join(","))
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
            .map(|r| (r["q"].as_str().unwrap().to_owned(), r["reply"].clone()))
            .collect();
        let fake = Fake::new(
            move |_, vars| match replies.get(vars["q"].as_str().unwrap()) {
                Some(r) => reply_of(r),
                None => Err(GhError::Paused("no scripted reply".into())),
            },
        );
        let sizes: Vec<usize> = case["pageSizes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| usize::try_from(s.as_u64().unwrap()).unwrap())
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
            .map(|c| json!({ "q": c.1["q"], "query": c.0 }))
            .collect();
        assert_eq!(Value::Array(seen), case["calls"], "{name}: searches");
    }
}

#[test]
fn gates_apply_as_the_typescript_code_applies_them() {
    let f = fixtures();
    let g = &f["gates"];
    let patterns: HashMap<String, String> = g["gates"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
        .collect();
    let rows = g["rows"].as_array().unwrap();
    let got = gate_rows(rows, |slug| {
        patterns.get(slug).and_then(|p| Regex::new(p).ok())
    });
    assert_eq!(Value::Array(got).to_string(), g["expected"].to_string());
    let none = gate_rows(rows, |_| None);
    assert_eq!(Value::Array(none).to_string(), g["noGates"].to_string());
}

#[test]
fn first_sightings_carry_as_the_typescript_code_carries_them() {
    let f = fixtures();
    let s = &f["seen"];
    let got = carry_seen_at(
        s["rows"].as_array().unwrap(),
        s["previous"].as_array().unwrap(),
        s["now"].as_str().unwrap(),
    );
    assert_eq!(Value::Array(got).to_string(), s["expected"].to_string());
}

#[tokio::test]
async fn the_full_read_carries_what_the_user_saw() {
    let f = fixtures();
    let case = &f["prs"][0];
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
    let seen: Vec<&str> = rows.iter().map(|r| r["seenAt"].as_str().unwrap()).collect();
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
        fake.calls.lock().unwrap().iter().all(|c| c.2),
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
