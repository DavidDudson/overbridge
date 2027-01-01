//! What `overbridge gh` asks the server (`POST /gh/read`) and gets back, and the `/gh/read` and
//! `/gh/invalidate` handlers, pure over the store: the HTTP layer only carries bodies and queries.

use std::sync::Arc;
use std::time::Duration;

use ob_ids::RepoSlug;
use serde_json::{Map, Value, json};

use crate::bulk::{BulkReply, GhBulk, GhBulkPolicy, GraphQl, ListValue, ReadOptions};
use crate::client::{ClientConfig, GhClient};
use crate::failure::GhFailure;
use crate::light::{build_light_queries, light_repository};
use crate::passthrough::{api_read, read_api, run_gh};
use crate::query::{
    build_heads_query, build_search_query, heads_object, is_safe_branch, parse_heads, parse_search,
};
use crate::rate::{RateGate, system_clock};
use ob_forge::{GhReply, GhRequest, Need};

/// Most numbers one items request may name.
pub(crate) const MAX_NUMBERS: usize = 200;
/// Most items one list request may ask for.
pub(crate) const MAX_LIST: usize = 100;
const MAX_HEADS: usize = 50;
const MAX_QUERY_CHARS: usize = 1000;
const MAX_BRANCH_CHARS: usize = 255;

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

/// Run one request against a store of this process alone, when no server serves one.
///
/// # Errors
/// GitHub cannot be reached (no token, no network), or the request's problem.
pub(crate) async fn read_locally(result: &GhRequest) -> Result<GhReply, GhFailure> {
    let gate = Arc::new(RateGate::for_process(system_clock()));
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

/// Reject a request the server should not run: too many items, a bad repo, an unknown state.
#[must_use]
pub fn request_problem(request: &GhRequest) -> Option<String> {
    match request {
        GhRequest::Items { repo, numbers, .. } => {
            if repo.parse::<RepoSlug>().is_err() {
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
            if repo.parse::<RepoSlug>().is_err() {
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
        GhRequest::Light {
            repo,
            numbers,
            branches,
            ..
        } => {
            if repo.parse::<RepoSlug>().is_err() {
                return Some("repo must be owner/name".into());
            }
            let asked = numbers.len().saturating_add(branches.len());
            if asked == 0 || numbers.len() > MAX_NUMBERS || numbers.contains(&0) {
                return Some(format!(
                    "numbers must be 1 to {MAX_NUMBERS} positive integers"
                ));
            }
            let long = |branch: &String| branch.is_empty() || branch.len() > MAX_BRANCH_CHARS;
            (branches.len() > MAX_NUMBERS || branches.iter().any(long))
                .then(|| format!("branches must be at most {MAX_NUMBERS} branch names"))
        }
        // the server's socket must never be a way to write past the guards
        GhRequest::Api { args, .. } => (!api_read(args).is_some_and(|read| read.cacheable))
            .then(|| "only a gh api read can be served".into()),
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
pub fn parse_request(body: &str) -> Result<GhRequest, GhFailure> {
    let bad = || GhFailure::Usage("body must be a JSON request".to_owned());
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
                    GhFailure::Usage(format!(
                        "numbers must be 1 to {MAX_NUMBERS} positive integers"
                    ))
                })?;
            let need = match value.get("need").and_then(Value::as_str) {
                Some("meta") => Need::Meta,
                Some("state") => Need::State,
                _ => return Err(GhFailure::Usage("need must be meta or state".into())),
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
        Some("light") => Ok(GhRequest::Light {
            repo: str_field(&value, "repo").ok_or_else(bad)?,
            numbers: value
                .get("numbers")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(Value::as_u64)
                .collect::<Option<Vec<u64>>>()
                .ok_or_else(bad)?,
            branches: value
                .get("branches")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|branch| branch.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
                .ok_or_else(bad)?,
            fresh: flag(&value, "fresh"),
        }),
        Some("api") => Ok(GhRequest::Api {
            args: value
                .get("args")
                .and_then(Value::as_array)
                .ok_or_else(bad)?
                .iter()
                .map(|arg| arg.as_str().map(str::to_owned))
                .collect::<Option<Vec<String>>>()
                .ok_or_else(bad)?,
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

async fn read_heads<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    repo: &str,
    heads: &[String],
    (state, limit): (&str, usize),
    fresh: bool,
) -> Result<GhReply, GhFailure> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let states = pr_states(state).unwrap_or(&[]);
    let key = format!("heads:{repo}:{state}:{limit}:{}", heads.join(","));
    let got = bulk
        .list(&key, fresh, || async {
            let query = build_heads_query(heads, states, limit.min(20))?;
            let vars = json!({ "owner": owner, "name": name });
            let parsed = bulk
                .query(&query, &vars, fresh, |value| {
                    parse_heads(value, repo, heads)
                })
                .await?;
            Ok(ListValue::Heads(parsed.value))
        })
        .await?;
    let ListValue::Heads(by_head) = got.value else {
        return Err(GhFailure::Missing("list read returned another kind".into()));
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

/// Run one request against the server's shared store or the CLI's throwaway one, so both answer the same.
///
/// # Errors
/// The request's problem, or a failed list read with nothing held to serve instead.
pub async fn run_gh_request<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    request: &GhRequest,
) -> Result<GhReply, GhFailure> {
    if let Some(problem) = request_problem(request) {
        return Err(GhFailure::Usage(problem));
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
        } => read_heads(bulk, repo, heads, (state, *limit), *fresh).await,
        GhRequest::Light {
            repo,
            numbers,
            branches,
            fresh,
        } => read_light(bulk, repo, (numbers, branches), *fresh).await,
        GhRequest::Api { args, fresh } => read_api(bulk, args, *fresh, run_gh)
            .await
            .map_err(GhFailure::Failed),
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
                return Err(GhFailure::Missing("list read returned another kind".into()));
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

/// A light read, one cached list per query it takes.
async fn read_light<Transport: GraphQl>(
    bulk: &GhBulk<Transport>,
    repo: &str,
    (numbers, branches): (&[u64], &[String]),
    fresh: bool,
) -> Result<GhReply, GhFailure> {
    let (owner, name) = repo.split_once('/').unwrap_or((repo, ""));
    let vars = json!({ "owner": owner, "name": name });
    let mut found = Map::new();
    let mut age_ms = 0;
    let mut error = None;

    // a live read sets what the pollers compare against: no batch read before it may answer them
    if fresh {
        bulk.outdate_light(repo);
    }
    for query in build_light_queries(numbers, branches) {
        let key = format!("light:{repo}:{query}");
        let got = bulk
            .raw(&key, (&query, &vars), fresh, |reply| {
                light_repository(reply).map(drop).map_err(String::from)
            })
            .await?;
        let ListValue::Raw(reply) = got.value else {
            return Err(GhFailure::Missing("list read returned another kind".into()));
        };
        found.extend(light_repository(&reply)?);
        age_ms = got.age_ms.max(age_ms);
        error = got.error.or(error);
    }
    Ok(GhReply {
        light: Some(Value::Object(found)),
        age_ms: Some(age_ms),
        error,
        ..GhReply::default()
    })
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
) -> Result<Invalidation, GhFailure> {
    if repo.is_some_and(|repo_name| repo_name.parse::<RepoSlug>().is_err()) {
        return Err(GhFailure::Usage("repo must be owner/name".into()));
    }
    if ws.is_some_and(|ws_name| !is_ws_name(ws_name)) {
        return Err(GhFailure::Usage("ws is not a workspace name".into()));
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
