//! Shared test doubles: a scripted GitHub and a clock.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::unused_async_trait_impl,
    reason = "each test crate uses part of this module"
)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ob_gh::{GhBulk, GhBulkPolicy, GhError, GraphQl, RateGate};
use serde_json::{Value, json};

pub type Script = dyn Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync;

/// A GitHub answering from a closure; logs every query and its variables.
#[expect(
    clippy::partial_pub_fields,
    reason = "the script is private; tests read the call log"
)]
pub struct Fake {
    script: Box<Script>,
    pub calls: Mutex<Vec<(String, Value, bool)>>,
}

impl Fake {
    pub fn new(
        script: impl Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            script: Box::new(script),
            calls: Mutex::new(Vec::new()),
        })
    }

    pub fn count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    pub fn query_at(&self, index: usize) -> String {
        self.calls.lock().unwrap()[index].0.clone()
    }
}

#[derive(Clone)]
pub struct Shared(pub Arc<Fake>);

impl GraphQl for Shared {
    #[expect(
        clippy::unused_async_trait_impl,
        reason = "the trait method is async; the fake answers at once"
    )]
    async fn query(&self, query: &str, variables: &Value, forced: bool) -> Result<Value, GhError> {
        self.0
            .calls
            .lock()
            .unwrap()
            .push((query.to_owned(), variables.clone(), forced));
        (self.0.script)(query, variables)
    }
}

pub struct Rig {
    pub bulk: GhBulk<Shared>,
    pub fake: Arc<Fake>,
    pub gate: Arc<RateGate>,
    pub now: Arc<AtomicU64>,
}

impl Rig {
    pub fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }
}

pub fn rig_with(
    script: impl Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync + 'static,
    policy: GhBulkPolicy,
) -> Rig {
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock: ob_gh::Clock = {
        let now = Arc::clone(&now);
        Arc::new(move || now.load(Ordering::SeqCst))
    };
    let gate = Arc::new(RateGate::new(Arc::clone(&clock)));
    let fake = Fake::new(script);
    let bulk = GhBulk::new(
        Shared(Arc::clone(&fake)),
        Arc::clone(&gate),
        clock,
        policy,
        Duration::from_millis(20),
    );
    Rig {
        bulk,
        fake,
        gate,
        now,
    }
}

/// Aliases `i<n>` named in an items query.
pub fn aliases(query: &str) -> Vec<u64> {
    query
        .split("issueOrPullRequest(number:")
        .skip(1)
        .filter_map(|text| text.split(')').next()?.parse().ok())
        .collect()
}

pub fn issue_node(number: u64, state: &str) -> Value {
    json!({
        "__typename": "Issue", "number": number, "title": format!("issue {number}"), "state": state,
        "url": format!("https://x/{number}"), "labels": { "nodes": [{ "name": "bug" }] },
        "closedAt": if state == "CLOSED" { json!("2026-01-02T03:04:05Z") } else { Value::Null },
        "closedByPullRequestsReferences": { "nodes": [{ "number": 900_u64.saturating_add(number), "state": "MERGED" }] }
    })
}

pub fn pr_node(number: u64, state: &str, checks: &str, sha: &str) -> Value {
    json!({
        "__typename": "PullRequest", "number": number, "title": format!("pr {number}"), "state": state,
        "url": format!("https://x/p{number}"), "isDraft": false, "headRefName": format!("b{number}"), "baseRefName": "main",
        "headRefOid": sha, "mergeable": "MERGEABLE", "mergeStateStatus": "CLEAN", "reviewDecision": null,
        "labels": { "nodes": [] }, "closingIssuesReferences": { "nodes": [{ "number": 1 }] },
        "reviewThreads": { "nodes": [{ "isResolved": true }, { "isResolved": false }] },
        "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": checks } } }] }
    })
}

/// A script serving `world` for items queries, costing 1 point with `remaining` left.
pub fn world(
    nodes: Vec<Value>,
    remaining: u64,
) -> impl Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync + 'static {
    move |query, _| {
        let mut repo = serde_json::Map::new();
        for number in aliases(query) {
            let node = nodes
                .iter()
                .find(|node| node["number"] == number)
                .cloned()
                .unwrap_or(Value::Null);
            repo.insert(format!("i{number}"), node);
        }
        Ok(
            json!({ "data": { "rateLimit": { "cost": 1, "remaining": remaining, "resetAt": "2099-01-01T00:00:00Z" }, "repository": repo } }),
        )
    }
}
