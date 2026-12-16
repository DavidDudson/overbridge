//! What `overbridge gh` asks the server (`POST /gh/read`) and what comes back (port of `src/gh-bulk-api.ts`), plus the
//! `/gh/read` and `/gh/invalidate` handlers. Both are pure over the store: the HTTP layer only carries bodies and queries.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::bulk::{
    BulkReply, GhBulk, GhBulkPolicy, GraphQl, ItemRead, ListValue, Need, ReadOptions,
};
use crate::client::{ClientConfig, GhClient};
use crate::item::GhItem;
use crate::query::{
    build_heads_query, build_search_query, heads_object, is_safe_branch, parse_heads, parse_search,
};
use crate::rate::{RateGate, system_clock};

/// Most numbers one items request may name.
pub const MAX_NUMBERS: usize = 200;
/// Most items one list request may ask for.
pub const MAX_LIST: usize = 100;
const MAX_HEADS: usize = 50;
const MAX_QUERY_CHARS: usize = 1000;

/// The GitHub states a `--state` flag names, as `pullRequests(states:)` takes them.
fn pr_states(state: &str) -> Option<&'static [&'static str]> {
    match state {
        "open" => Some(&["OPEN"]),
        "closed" => Some(&["CLOSED"]),
        "merged" => Some(&["MERGED"]),
        "all" => Some(&[]),
        _ => None,
    }
}

/// One read the server is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GhRequest {
    /// Issues and PRs of one repo by number.
    Items {
        /// `owner/name`.
        repo: String,
        /// The numbers.
        numbers: Vec<u64>,
        /// What the answer must cover.
        need: Need,
        /// Read live.
        fresh: bool,
        /// The answer must hold the body.
        body: bool,
        /// The answer must hold the closing links.
        links: bool,
        /// The caller's local commit per PR.
        heads: BTreeMap<u64, String>,
    },
    /// PRs of each branch.
    Heads {
        /// `owner/name`.
        repo: String,
        /// Branch names.
        heads: Vec<String>,
        /// `open`, `closed`, `merged` or `all`.
        state: String,
        /// Items per branch, at most.
        limit: usize,
        /// Read live.
        fresh: bool,
    },
    /// A search.
    Search {
        /// The search text.
        query: String,
        /// Items, at most.
        limit: usize,
        /// Read live.
        fresh: bool,
    },
}

impl GhRequest {
    /// The `POST /gh/read` body: what `parse_request` and the TypeScript server read.
    #[must_use]
    pub fn to_body(&self) -> String {
        let need = |n: Need| match n {
            Need::Meta => "meta",
            Need::State => "state",
        };
        match self {
            Self::Items {
                repo,
                numbers,
                need: n,
                fresh,
                body,
                links,
                heads,
            } => {
                let mut v = json!({
                    "op": "items", "repo": repo, "numbers": numbers, "need": need(*n),
                    "fresh": fresh, "body": body, "links": links,
                });
                if let (false, Some(o)) = (heads.is_empty(), v.as_object_mut()) {
                    o.insert(
                        "heads".to_owned(),
                        Value::Object(heads.iter().map(|(k, h)| (k.to_string(), json!(h))).collect()),
                    );
                }
                v
            }
            Self::Heads {
                repo,
                heads,
                state,
                limit,
                fresh,
            } => json!({
                "op": "heads", "repo": repo, "heads": heads, "state": state, "limit": limit, "fresh": fresh,
            }),
            Self::Search {
                query,
                limit,
                fresh,
            } => json!({ "op": "search", "query": query, "limit": limit, "fresh": fresh }),
        }
        .to_string()
    }
}

/// Read a server's reply body.
///
/// # Errors
/// The body is not a reply.
pub fn parse_reply(body: &str) -> Result<GhReply, String> {
    serde_json::from_str(body).map_err(|e| format!("the server's reply is not a gh reply: {e}"))
}

/// Run one request against a store of this process alone: the answer when no server serves one.
///
/// # Errors
/// GitHub cannot be reached (no token, no network), or the request's problem.
pub async fn read_locally(r: &GhRequest) -> Result<GhReply, String> {
    let gate = Arc::new(RateGate::new(system_clock()));
    let client = GhClient::connect(ClientConfig::default(), Arc::clone(&gate))
        .await
        .map_err(|e| e.to_string())?;
    let bulk = GhBulk::new(
        client,
        gate,
        system_clock(),
        GhBulkPolicy::default(),
        Duration::from_millis(100),
    );

    run_gh_request(&bulk, r).await
}

/// The answer to a [`GhRequest`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhReply {
    /// An items read: each number's answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub items: Option<BTreeMap<u64, ItemRead>>,
    /// A list read: the items in order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub list: Option<Vec<GhItem>>,
    /// A heads read: the items by branch.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by_head: Option<Map<String, Value>>,
    /// A search read: matches GitHub counted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
    /// A list read: 0 when live.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_ms: Option<u64>,
    /// Why data is missing or old.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn is_slug(s: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    };
    s.split_once('/').is_some_and(|(o, n)| part(o) && part(n))
}

/// Reject a request the server should not run: too many items, a bad repo, an unknown state.
#[must_use]
pub fn request_problem(r: &GhRequest) -> Option<String> {
    match r {
        GhRequest::Items { repo, numbers, .. } => {
            if !is_slug(repo) {
                return Some("repo must be owner/name".into());
            }
            if numbers.is_empty() || numbers.len() > MAX_NUMBERS || numbers.contains(&0) {
                return Some(format!(
                    "numbers must be 1 to {MAX_NUMBERS} positive integers"
                ));
            }
            None
        }
        GhRequest::Heads {
            repo, heads, state, ..
        } => {
            if !is_slug(repo) {
                return Some("repo must be owner/name".into());
            }
            if heads.is_empty() || heads.len() > MAX_HEADS {
                return Some(format!("heads must be 1 to {MAX_HEADS} branch names"));
            }
            if let Some(bad) = heads.iter().find(|h| !is_safe_branch(h)) {
                return Some(format!(
                    "branch name {bad:?} has characters a query cannot carry"
                ));
            }
            pr_states(state)
                .is_none()
                .then(|| "state must be open, closed, merged or all".into())
        }
        GhRequest::Search { query, .. } => (query.trim().is_empty()
            || query.chars().count() > MAX_QUERY_CHARS)
            .then(|| format!("query must be 1 to {MAX_QUERY_CHARS} characters")),
    }
}

fn str_field(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

fn flag(v: &Value, k: &str) -> bool {
    v.get(k).and_then(Value::as_bool) == Some(true)
}

/// Read a request body; `Err` is the text of a 400.
///
/// # Errors
/// The body is not JSON, or lacks what its `op` needs.
pub fn parse_request(body: &str) -> Result<GhRequest, String> {
    let bad = || "body must be a JSON request".to_owned();
    let v: Value = serde_json::from_str(body).ok().ok_or_else(bad)?;
    let limit = |v: &Value| match v.get("limit").and_then(Value::as_i64) {
        Some(l) if l < 1 => 1,
        Some(l) => usize::try_from(l).map_or(MAX_LIST, |l| l.min(MAX_LIST)),
        None => 30,
    };
    match v.get("op").and_then(Value::as_str) {
        Some("items") => {
            let numbers = v
                .get("numbers")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|n| n.as_u64().filter(|n| *n > 0))
                .collect::<Option<Vec<u64>>>()
                .ok_or_else(|| format!("numbers must be 1 to {MAX_NUMBERS} positive integers"))?;
            let need = match v.get("need").and_then(Value::as_str) {
                Some("meta") => Need::Meta,
                Some("state") => Need::State,
                _ => return Err("need must be meta or state".into()),
            };
            let heads = v
                .get("heads")
                .and_then(Value::as_object)
                .map_or_default(|m| {
                    m.iter()
                        .filter_map(|(k, v)| Some((k.parse().ok()?, v.as_str()?.to_owned())))
                        .collect()
                });
            Ok(GhRequest::Items {
                repo: str_field(&v, "repo").ok_or_else(bad)?,
                numbers,
                need,
                fresh: flag(&v, "fresh"),
                body: flag(&v, "body"),
                links: flag(&v, "links"),
                heads,
            })
        }
        Some("heads") => Ok(GhRequest::Heads {
            repo: str_field(&v, "repo").ok_or_else(bad)?,
            heads: v
                .get("heads")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .filter_map(|h| h.as_str().map(str::to_owned))
                .collect(),
            state: str_field(&v, "state").ok_or_else(bad)?,
            limit: limit(&v),
            fresh: flag(&v, "fresh"),
        }),
        Some("search") => Ok(GhRequest::Search {
            query: str_field(&v, "query").ok_or_else(bad)?,
            limit: limit(&v),
            fresh: flag(&v, "fresh"),
        }),
        _ => Err(bad()),
    }
}

/// Run one request against a store, the server's shared one or a throwaway one in the CLI, so both answer the same.
///
/// # Errors
/// The request's problem, or a failed list read with nothing held to serve instead.
pub async fn run_gh_request<T: GraphQl>(
    bulk: &GhBulk<T>,
    r: &GhRequest,
) -> Result<GhReply, String> {
    if let Some(problem) = request_problem(r) {
        return Err(problem);
    }
    match r {
        GhRequest::Items {
            repo,
            numbers,
            need,
            fresh,
            body,
            links,
            heads,
        } => {
            let ro = ReadOptions {
                need: *need,
                fresh: *fresh,
                body: *body,
                links: *links,
                heads: heads.clone(),
            };
            let BulkReply { items, error } = bulk.read(repo, numbers, &ro).await;
            Ok(GhReply {
                items: Some(items),
                error,
                ..GhReply::default()
            })
        }
        GhRequest::Heads {
            repo,
            heads,
            state,
            limit,
            fresh,
        } => {
            let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
            let states = pr_states(state).unwrap_or(&[]);
            let key = format!("heads:{repo}:{state}:{limit}:{}", heads.join(","));
            let got = bulk
                .list(&key, *fresh, || async {
                    let query = build_heads_query(heads, states, (*limit).min(20))?;
                    let vars = json!({ "owner": owner, "name": name });
                    let p = bulk
                        .query(&query, &vars, *fresh, |v| parse_heads(v, repo, heads))
                        .await?;
                    Ok(ListValue::Heads(p.value))
                })
                .await?;
            let ListValue::Heads(by_head) = got.value else {
                return Err("list read returned another kind".into());
            };
            Ok(GhReply {
                list: Some(by_head.iter().flat_map(|(_, v)| v.clone()).collect()),
                by_head: Some(heads_object(&by_head)),
                age_ms: Some(got.age_ms),
                error: got.error,
                ..GhReply::default()
            })
        }
        GhRequest::Search {
            query,
            limit,
            fresh,
        } => {
            let key = format!("search:{limit}:{query}");
            let got = bulk
                .list(&key, *fresh, || async {
                    let vars = json!({ "q": query });
                    let p = bulk
                        .query(&build_search_query(*limit), &vars, *fresh, |v| {
                            parse_search(v, "")
                        })
                        .await?;
                    Ok(ListValue::Search(p.value))
                })
                .await?;
            let ListValue::Search(s) = got.value else {
                return Err("list read returned another kind".into());
            };
            Ok(GhReply {
                list: Some(s.items),
                total: Some(s.total),
                age_ms: Some(got.age_ms),
                error: got.error,
                ..GhReply::default()
            })
        }
    }
}

/// `POST /gh/read`: the status and JSON body to answer with.
pub async fn handle_read<T: GraphQl>(bulk: &GhBulk<T>, body: &str) -> (u16, Value) {
    let request = match parse_request(body) {
        Ok(r) => r,
        Err(e) => return (400, json!({ "error": e })),
    };
    if let Some(problem) = request_problem(&request) {
        return (400, json!({ "error": problem }));
    }
    match run_gh_request(bulk, &request).await {
        Ok(reply) => (200, serde_json::to_value(reply).unwrap_or(Value::Null)),
        Err(e) => (500, json!({ "error": e })),
    }
}

/// What a write may have changed: a repo and numbers, or a workspace whose repos the caller resolves.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Invalidation {
    /// `owner/name`.
    pub repo: Option<String>,
    /// A workspace name.
    pub ws: Option<String>,
    /// PR or issue numbers.
    pub numbers: Vec<u64>,
}

fn is_ws_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
}

/// Read the query of `POST /gh/invalidate?repo=&ws=&numbers=`; `Err` is the text of a 400.
///
/// # Errors
/// A repo that is not `owner/name`, or a workspace name with odd characters.
pub fn parse_invalidation(
    repo: Option<&str>,
    ws: Option<&str>,
    numbers: Option<&str>,
) -> Result<Invalidation, String> {
    if repo.is_some_and(|r| !is_slug(r)) {
        return Err("repo must be owner/name".into());
    }
    if ws.is_some_and(|w| !is_ws_name(w)) {
        return Err("ws is not a workspace name".into());
    }
    Ok(Invalidation {
        repo: repo.filter(|r| !r.is_empty()).map(str::to_owned),
        ws: ws.filter(|w| !w.is_empty()).map(str::to_owned),
        numbers: numbers
            .unwrap_or_default()
            .split(',')
            .filter_map(|n| n.parse::<u64>().ok().filter(|n| *n > 0))
            .collect(),
    })
}

/// `POST /gh/invalidate`: drop what the write may have changed. `repos_of_ws` names the repos a workspace holds.
pub fn handle_invalidate<T: GraphQl>(
    bulk: &GhBulk<T>,
    scope: &Invalidation,
    repos_of_ws: impl Fn(&str) -> Vec<String>,
) -> Value {
    handle_invalidate_with(bulk, scope, repos_of_ws, |_, _| 0)
}

/// [`handle_invalidate`], also dropping what `also` holds for each repo (the PR context store); its count adds to `touched`.
pub fn handle_invalidate_with<T: GraphQl>(
    bulk: &GhBulk<T>,
    scope: &Invalidation,
    repos_of_ws: impl Fn(&str) -> Vec<String>,
    also: impl Fn(&str, &[u64]) -> usize,
) -> Value {
    let repos: Vec<String> = match (&scope.repo, &scope.ws) {
        (Some(repo), _) => vec![repo.clone()],
        (None, Some(ws)) => repos_of_ws(ws),
        (None, None) => Vec::new(),
    };
    let touched: usize = repos
        .iter()
        .map(|r| bulk.invalidate(r, &scope.numbers) + also(r, &scope.numbers))
        .sum();
    json!({ "touched": touched })
}
