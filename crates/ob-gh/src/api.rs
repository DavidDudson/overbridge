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
use crate::error::{ReadError, RequestError};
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
        let need = |num: Need| match num {
            Need::Meta => "meta",
            Need::State => "state",
        };
        match self {
            Self::Items {
                repo,
                numbers,
                need: num,
                fresh,
                body,
                links,
                heads,
            } => {
                let mut val = json!({
                    "op": "items", "repo": repo, "numbers": numbers, "need": need(*num),
                    "fresh": fresh, "body": body, "links": links,
                });
                if let (false, Some(opts)) = (heads.is_empty(), val.as_object_mut()) {
                    opts.insert(
                        "heads".to_owned(),
                        Value::Object(heads.iter().map(|(kind, handle)| (kind.to_string(), json!(handle))).collect()),
                    );
                }
                val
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
pub fn parse_reply(body: &str) -> Result<GhReply, ReadError> {
    serde_json::from_str(body).map_err(|entry| ReadError::BadReply(entry.to_string()))
}

/// Run one request against a store of this process alone: the answer when no server serves one.
///
/// # Errors
/// GitHub cannot be reached (no token, no network), or the request's problem.
pub async fn read_locally(result: &GhRequest) -> Result<GhReply, ReadError> {
    let gate = Arc::new(RateGate::new(system_clock()));
    let client = GhClient::connect(ClientConfig::default(), Arc::clone(&gate)).await?;
    let bulk = GhBulk::new(
        client,
        gate,
        system_clock(),
        GhBulkPolicy::default(),
        Duration::from_millis(100),
    );

    run_gh_request(&bulk, result).await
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

fn is_slug(text: &str) -> bool {
    let part = |part_text: &str| {
        !part_text.is_empty()
            && part_text
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    text.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// Reject a request the server should not run: too many items, a bad repo, an unknown state.
#[must_use]
pub fn request_problem(request: &GhRequest) -> Option<String> {
    match request {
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
            if let Some(bad) = heads.iter().find(|head| !is_safe_branch(head)) {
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

fn str_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool) == Some(true)
}

/// Read a request body; `Err` is the text of a 400.
///
/// # Errors
/// The body is not JSON, or lacks what its `op` needs.
pub fn parse_request(body: &str) -> Result<GhRequest, RequestError> {
    let bad = || RequestError::Body;
    let value: Value = serde_json::from_str(body).ok().ok_or_else(bad)?;
    let limit = |value: &Value| match value.get("limit").and_then(Value::as_i64) {
        Some(limit_value) if limit_value < 1 => 1,
        Some(limit_value) => {
            usize::try_from(limit_value).map_or(MAX_LIST, |limit_value| limit_value.min(MAX_LIST))
        }
        None => 30,
    };
    match value.get("op").and_then(Value::as_str) {
        Some("items") => {
            let numbers = value
                .get("numbers")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|number| number.as_u64().filter(|number| *number > 0))
                .collect::<Option<Vec<u64>>>()
                .ok_or_else(|| {
                    RequestError::Invalid(format!(
                        "numbers must be 1 to {MAX_NUMBERS} positive integers"
                    ))
                })?;
            let need = match value.get("need").and_then(Value::as_str) {
                Some("meta") => Need::Meta,
                Some("state") => Need::State,
                _ => {
                    return Err(RequestError::Invalid("need must be meta or state".into()));
                }
            };
            let heads = value
                .get("heads")
                .and_then(Value::as_object)
                .map_or_default(|map| {
                    map.iter()
                        .filter_map(|(key, text)| {
                            Some((key.parse().ok()?, text.as_str()?.to_owned()))
                        })
                        .collect()
                });
            Ok(GhRequest::Items {
                repo: str_field(&value, "repo").ok_or_else(bad)?,
                numbers,
                need,
                fresh: flag(&value, "fresh"),
                body: flag(&value, "body"),
                links: flag(&value, "links"),
                heads,
            })
        }
        Some("heads") => Ok(GhRequest::Heads {
            repo: str_field(&value, "repo").ok_or_else(bad)?,
            heads: value
                .get("heads")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .filter_map(|head| head.as_str().map(str::to_owned))
                .collect(),
            state: str_field(&value, "state").ok_or_else(bad)?,
            limit: limit(&value),
            fresh: flag(&value, "fresh"),
        }),
        Some("search") => Ok(GhRequest::Search {
            query: str_field(&value, "query").ok_or_else(bad)?,
            limit: limit(&value),
            fresh: flag(&value, "fresh"),
        }),
        _ => Err(bad()),
    }
}

/// Run one request against a store, the server's shared one or a throwaway one in the CLI, so both answer the same.
///
/// # Errors
/// The request's problem, or a failed list read with nothing held to serve instead.
pub async fn run_gh_request<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    request: &GhRequest,
) -> Result<GhReply, ReadError> {
    if let Some(problem) = request_problem(request) {
        return Err(RequestError::Invalid(problem).into());
    }
    match request {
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
                    let parsed = bulk
                        .query(&query, &vars, *fresh, |value| {
                            parse_heads(value, repo, heads)
                        })
                        .await?;
                    Ok(ListValue::Heads(parsed.value))
                })
                .await?;
            let ListValue::Heads(by_head) = got.value else {
                return Err(ReadError::WrongList);
            };
            Ok(GhReply {
                list: Some(
                    by_head
                        .iter()
                        .flat_map(|(_, pulls)| pulls.clone())
                        .collect(),
                ),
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
                    let parsed = bulk
                        .query(&build_search_query(*limit), &vars, *fresh, |value| {
                            parse_search(value, "")
                        })
                        .await?;
                    Ok(ListValue::Search(parsed.value))
                })
                .await?;
            let ListValue::Search(search) = got.value else {
                return Err(ReadError::WrongList);
            };
            Ok(GhReply {
                list: Some(search.items),
                total: Some(search.total),
                age_ms: Some(got.age_ms),
                error: got.error,
                ..GhReply::default()
            })
        }
    }
}

/// `POST /gh/read`: the status and JSON body to answer with.
pub async fn handle_read<Transport: GraphQl>(bulk: &GhBulk<Transport>, body: &str) -> (u16, Value) {
    let request = match parse_request(body) {
        Ok(request) => request,
        Err(err) => return (400, json!({ "error": err.to_string() })),
    };
    if let Some(problem) = request_problem(&request) {
        return (400, json!({ "error": problem }));
    }
    match run_gh_request(bulk, &request).await {
        Ok(reply) => (200, serde_json::to_value(reply).unwrap_or(Value::Null)),
        Err(err) => (500, json!({ "error": err.to_string() })),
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

fn is_ws_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// Read the query of `POST /gh/invalidate?repo=&ws=&numbers=`; `Err` is the text of a 400.
///
/// # Errors
/// A repo that is not `owner/name`, or a workspace name with odd characters.
pub fn parse_invalidation(
    repo: Option<&str>,
    ws: Option<&str>,
    numbers: Option<&str>,
) -> Result<Invalidation, RequestError> {
    if repo.is_some_and(|repo_name| !is_slug(repo_name)) {
        return Err(RequestError::Repo);
    }
    if ws.is_some_and(|ws_name| !is_ws_name(ws_name)) {
        return Err(RequestError::Workspace);
    }
    Ok(Invalidation {
        repo: repo
            .filter(|repo_name| !repo_name.is_empty())
            .map(str::to_owned),
        ws: ws.filter(|ws_name| !ws_name.is_empty()).map(str::to_owned),
        numbers: numbers
            .unwrap_or_default()
            .split(',')
            .filter_map(|number| number.parse::<u64>().ok().filter(|number| *number > 0))
            .collect(),
    })
}

/// `POST /gh/invalidate`: drop what the write may have changed. `repos_of_ws` names the repos a workspace holds.
pub fn handle_invalidate<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    scope: &Invalidation,
    repos_of_ws: impl Fn(&str) -> Vec<String>,
) -> Value {
    handle_invalidate_with(bulk, scope, repos_of_ws, |_, _| 0)
}

/// [`handle_invalidate`], also dropping what `also` holds for each repo (the PR context store); its count adds to `touched`.
pub fn handle_invalidate_with<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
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
        .map(|repo_name| {
            bulk.invalidate(repo_name, &scope.numbers)
                .saturating_add(also(repo_name, &scope.numbers))
        })
        .sum();
    json!({ "touched": touched })
}
