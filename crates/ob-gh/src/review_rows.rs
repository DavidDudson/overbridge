//! The reviews list: one GraphQL search per owner, each result as a row (port of `src/review-batch.ts` and `readReviews` in
//! `src/prlist-refresh.ts`). Who each request names (me or a team of mine) tells a direct request from a team's; the rows
//! carry what Copilot, `CodeRabbit`, CI and merge state say about the PR.

use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::bulk::GraphQl;
use crate::gates::{ci_from_rollup, pending_checks};
use crate::probe::{REVIEW_PAGE_SIZE, review_search_string};
use crate::query::{nodes_of, obj_of, str_of};
use crate::reviewers::{
    Author, Check, Comment, Request, Review, ReviewerView, Thread, count_unresolved,
    reviewer_statuses,
};
use crate::time::parse_utc;

/// The fields of a review request's PR. `review-requested:<me>` matches a request to me and to a team I belong to, so
/// `reviewRequests` is what tells the two apart.
pub(crate) const REVIEW_FIELDS: &str = r"
  number title url isDraft updatedAt mergeable reviewDecision headRefOid headRefName baseRefName isCrossRepository
  author { login }
  repository { nameWithOwner }
  reviewRequests(first: 20) { nodes { requestedReviewer {
    __typename
    ... on User { login }
    ... on Bot { login }
    ... on Team { slug organization { login } }
  } } }
  latestReviews(first: 20) { nodes { author { login } state submittedAt url commit { oid } } }
  comments(last: 30) { nodes { author { login } body createdAt url } }
  reviewThreads(first: 100) { nodes { isResolved comments(first: 1) { nodes { author { login } } } } }
  commits(last: 1) { nodes { commit { statusCheckRollup {
    state
    contexts(first: 50) { pageInfo { hasNextPage } nodes {
      __typename
      ... on CheckRun { name status conclusion detailsUrl }
      ... on StatusContext { context state targetUrl }
    } }
  } } } }";

/// The search for up to `page_size` PRs: GitHub charges about a point per PR asked for (its review threads), so callers size it to the list.
#[must_use]
pub fn review_query(page_size: usize) -> String {
    format!(
        "query($q: String!) {{ search(query: $q, type: ISSUE, first: {page_size}) {{ nodes {{ ... on PullRequest {{{REVIEW_FIELDS} }} }} }} }}"
    )
}

/// Whether `me` is named directly, and the teams (`org/slug`) that are.
fn requested_of(node: &Value, me: &str) -> (bool, Vec<String>) {
    let reviewers: Vec<&Value> = nodes_of(node.get("reviewRequests"))
        .into_iter()
        .filter_map(|n| obj_of(n, "requestedReviewer"))
        .collect();
    let me = me.to_lowercase();
    let direct = reviewers
        .iter()
        .any(|r| str_of(r, "login").is_some_and(|l| l.to_lowercase() == me));
    let teams = reviewers
        .iter()
        .filter_map(|r| {
            let slug = str_of(r, "slug").filter(|s| !s.is_empty())?;
            let org = obj_of(r, "organization")
                .and_then(|o| str_of(o, "login"))
                .unwrap_or("");
            let full = format!("{org}/{slug}");
            Some(
                full.strip_prefix('/')
                    .map_or_else(|| full.clone(), str::to_owned),
            )
        })
        .collect();
    (direct, teams)
}

fn own(node: &Value, key: &str) -> Option<String> {
    str_of(node, key).map(str::to_owned)
}

fn view_of(node: &Value, checks: Vec<Check>) -> ReviewerView {
    ReviewerView {
        review_requests: nodes_of(node.get("reviewRequests"))
            .into_iter()
            .filter_map(|n| obj_of(n, "requestedReviewer"))
            .filter_map(|r| str_of(r, "login").filter(|l| !l.is_empty()))
            .map(|login| Request {
                login: Some(login.to_owned()),
                name: None,
            })
            .collect(),
        latest_reviews: nodes_of(node.get("latestReviews"))
            .into_iter()
            .map(|r| Review {
                author: Author::of(r),
                state: own(r, "state"),
                submitted_at: own(r, "submittedAt"),
                url: own(r, "url"),
            })
            .collect(),
        comments: nodes_of(node.get("comments"))
            .into_iter()
            .map(|c| Comment {
                author: Author::of(c),
                body: own(c, "body"),
                created_at: own(c, "createdAt"),
                url: own(c, "url"),
            })
            .collect(),
        checks,
        unresolved: count_unresolved(&Thread::all(node.get("reviewThreads"))),
    }
}

fn truthy(node: &Value, key: &str) -> Option<String> {
    own(node, key).filter(|s| !s.is_empty())
}

/// One search result as a row.
#[must_use]
pub fn row_from_node(node: &Value, me: &str) -> Value {
    let (asked_me, teams) = requested_of(node, me);
    let rollup = node.pointer("/commits/nodes/0/commit/statusCheckRollup");
    let contexts = rollup.and_then(|r| r.get("contexts"));
    let view = view_of(
        node,
        nodes_of(contexts).into_iter().map(Check::of).collect(),
    );
    let url = str_of(node, "url").unwrap_or("");
    let direct = asked_me || teams.is_empty();
    let mut row = Map::new();
    row.insert(
        "repo".into(),
        obj_of(node, "repository")
            .and_then(|r| str_of(r, "nameWithOwner"))
            .unwrap_or("")
            .into(),
    );
    for key in ["number", "title", "url"] {
        if let Some(v) = node.get(key) {
            row.insert(key.into(), v.clone());
        }
    }
    row.insert(
        "author".into(),
        obj_of(node, "author")
            .and_then(|a| str_of(a, "login"))
            .unwrap_or("")
            .into(),
    );
    for (from, to) in [("isDraft", "draft"), ("updatedAt", "updatedAt")] {
        if let Some(v) = node.get(from) {
            row.insert(to.into(), v.clone());
        }
    }
    let state = rollup.and_then(|r| str_of(r, "state"));
    row.insert("ci".into(), ci_from_rollup(state).into());
    row.insert("bots".into(), Value::Array(reviewer_statuses(&view, url)));
    row.insert(
        "group".into(),
        if direct { "direct" } else { "team" }.into(),
    );
    if let Some(head) = truthy(node, "headRefOid") {
        row.insert("head".into(), head.into());
    }
    let cut = contexts
        .and_then(|c| obj_of(c, "pageInfo"))
        .and_then(|p| p.get("hasNextPage"));
    if cut == Some(&Value::Bool(true)) {
        row.insert("checksCut".into(), true.into());
    }
    if state == Some("PENDING") {
        row.insert("pending".into(), pending_checks(&view.checks).into());
    }
    for (from, to) in [
        ("mergeable", "mergeable"),
        ("headRefName", "branch"),
        ("baseRefName", "base"),
    ] {
        if let Some(v) = truthy(node, from) {
            row.insert(to.into(), v.into());
        }
    }
    if node
        .get("isCrossRepository")
        .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)))
    {
        row.insert("crossRepo".into(), true.into());
    }
    if let Some(d) = truthy(node, "reviewDecision") {
        row.insert("decision".into(), d.into());
    }
    if !direct {
        row.insert("via".into(), teams.join(", ").into());
    }
    let reviews = reviews_of(node);
    if !reviews.is_empty() {
        row.insert("reviews".into(), Value::Array(reviews));
    }
    Value::Object(row)
}

/// Each reviewer's latest review as a row keeps it: who, what they said, when, and the commit reviewed (for decorators).
fn reviews_of(node: &Value) -> Vec<Value> {
    nodes_of(node.get("latestReviews"))
        .into_iter()
        .map(|r| {
            let mut review = Map::new();
            review.insert(
                "author".into(),
                obj_of(r, "author")
                    .and_then(|a| str_of(a, "login"))
                    .unwrap_or("")
                    .into(),
            );
            review.insert("state".into(), str_of(r, "state").unwrap_or("").into());
            if let Some(at) = str_of(r, "submittedAt").filter(|s| !s.is_empty()) {
                review.insert("submittedAt".into(), at.into());
            }
            if let Some(oid) = obj_of(r, "commit")
                .and_then(|c| str_of(c, "oid"))
                .filter(|s| !s.is_empty())
            {
                review.insert("commit".into(), oid.into());
            }
            Value::Object(review)
        })
        .collect()
}

/// Rows from one reply; a result that is not a PR with a number and a repository is skipped. A PR found by two searches is kept once by [`merge_rows`].
#[must_use]
pub fn rows_from_reviews(reply: &Value, me: &str) -> Vec<Value> {
    reply
        .pointer("/data/search/nodes")
        .and_then(Value::as_array)
        .map_or_default(|nodes| {
            nodes
                .iter()
                .filter(|n| n.get("number").is_some_and(Value::is_number))
                .filter(|n| n.get("repository").is_some_and(Value::is_object))
                .map(|n| row_from_node(n, me))
                .collect()
        })
}

/// Rows deduplicated by URL (a PR in two owners' searches), newest update first. A row with no readable time sorts last.
#[must_use]
pub fn merge_rows(lists: Vec<Vec<Value>>) -> Vec<Value> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut rows: Vec<Value> = Vec::new();
    for row in lists.into_iter().flatten() {
        let url = str_of(&row, "url").unwrap_or("").to_owned();
        if let Some(slot) = at.get(&url).copied().and_then(|i| rows.get_mut(i)) {
            *slot = row;
        } else {
            at.insert(url, rows.len());
            rows.push(row);
        }
    }
    let time = |r: &Value| str_of(r, "updatedAt").and_then(parse_utc).map(i128::from);
    rows.sort_by_key(|r| std::cmp::Reverse(time(r).unwrap_or(i128::MIN)));
    rows
}

/// Keep only rows in `orgs` (`owner/name`); no orgs means every owner.
#[must_use]
pub fn filter_orgs(rows: Vec<Value>, orgs: &[String]) -> Vec<Value> {
    if orgs.is_empty() {
        return rows;
    }
    let prefixes: Vec<String> = orgs
        .iter()
        .map(|o| format!("{}/", o.to_lowercase()))
        .collect();
    rows.into_iter()
        .filter(|r| {
            let repo = str_of(r, "repo").unwrap_or("").to_lowercase();
            prefixes.iter().any(|p| repo.starts_with(p.as_str()))
        })
        .collect()
}

/// The reviews asked of me: one GraphQL search per owner (none: one over every owner), so each row carries its request, bots, CI
/// and merge state. `page_sizes` sizes each search, in `orgs` order.
///
/// # Errors
/// The failure of a search, as text.
pub async fn read_reviews<G: GraphQl>(
    gql: &G,
    orgs: &[String],
    page_sizes: &[usize],
    login: &str,
    forced: bool,
) -> Result<Vec<Value>, String> {
    let owners: Vec<Option<&str>> = if orgs.is_empty() {
        vec![None]
    } else {
        orgs.iter().map(|o| Some(o.as_str())).collect()
    };
    let mut lists = Vec::with_capacity(owners.len());
    for (i, org) in owners.into_iter().enumerate() {
        let size = page_sizes.get(i).copied().unwrap_or(REVIEW_PAGE_SIZE);
        let vars = serde_json::json!({ "q": review_search_string(login, org) });
        let reply = gql
            .query(&review_query(size), &vars, forced)
            .await
            .map_err(|e| format!("gh api graphql failed: {e}"))?;
        lists.push(rows_from_reviews(&reply, login));
    }
    Ok(filter_orgs(merge_rows(lists), orgs))
}
