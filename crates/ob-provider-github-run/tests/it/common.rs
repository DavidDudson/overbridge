//! Shared test doubles: a scripted GitHub and a clock.

use std::sync::PoisonError;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use ob_ghcli::RateGate;
use ob_provider_github_run::{GhBulk, GhBulkPolicy, GhError, GraphQl};
use serde_json::{Value, json};

/// The data behind a lock, even after a panic poisoned it: a test double must keep answering.
pub(crate) fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(crate) type Script = dyn Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync;

/// A GitHub answering from a closure; logs every query and its variables.
pub(crate) struct Fake {
    pub(crate) script: Box<Script>,
    pub(crate) calls: Mutex<Vec<(String, Value, bool)>>,
}

impl Fake {
    pub(crate) fn new(
        script: impl Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            script: Box::new(script),
            calls: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn count(&self) -> usize {
        locked(&self.calls).len()
    }

    pub(crate) fn query_at(&self, index: usize) -> String {
        locked(&self.calls)
            .get(index)
            .map_or_else(String::new, |call| call.0.clone())
    }
}

#[derive(Clone)]
pub(crate) struct Shared(pub(crate) Arc<Fake>);

impl GraphQl for Shared {
    fn query(
        &self,
        query: &str,
        variables: &Value,
        forced: bool,
    ) -> impl Future<Output = Result<Value, GhError>> + Send {
        locked(&self.0.calls).push((query.to_owned(), variables.clone(), forced));
        std::future::ready((self.0.script)(query, variables))
    }
}

pub(crate) struct Rig {
    pub(crate) bulk: GhBulk<Shared>,
    pub(crate) fake: Arc<Fake>,
    pub(crate) gate: Arc<RateGate>,
    pub(crate) now: Arc<AtomicU64>,
}

impl Rig {
    pub(crate) fn advance(&self, ms: u64) {
        self.now.fetch_add(ms, Ordering::SeqCst);
    }
}

pub(crate) fn rig_with(
    script: impl Fn(&str, &Value) -> Result<Value, GhError> + Send + Sync + 'static,
    policy: GhBulkPolicy,
) -> Rig {
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock: ob_ghcli::Clock = {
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
pub(crate) fn aliases(query: &str) -> Vec<u64> {
    query
        .split("issueOrPullRequest(number:")
        .skip(1)
        .filter_map(|text| text.split(')').next()?.parse().ok())
        .collect()
}

pub(crate) fn issue_node(number: u64, state: &str) -> Value {
    json!({
        "__typename": "Issue", "number": number, "title": format!("issue {number}"), "state": state,
        "url": format!("https://x/{number}"), "labels": { "nodes": [{ "name": "bug" }] },
        "closedAt": if state == "CLOSED" { json!("2026-01-02T03:04:05Z") } else { Value::Null },
        "closedByPullRequestsReferences": { "nodes": [{ "number": 900_u64.saturating_add(number), "state": "MERGED" }] }
    })
}

pub(crate) fn pr_node(number: u64, state: &str, checks: &str, sha: &str) -> Value {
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
pub(crate) fn world(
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
