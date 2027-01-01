//! The reviews list: one GraphQL search per owner, a row per result. Who a request names (me or my team) tells direct from team;
//! rows carry Copilot, `CodeRabbit`, CI and merge state.

use jiff::Timestamp;
use ob_prlist::{Bots, Check, Comment, Lookup, Request, Reuse, Review, ReviewerView, insert_refs};
use std::collections::HashMap;

use serde_json::{Map, Value};

use crate::GhError;
use crate::bulk::GraphQl;
use crate::failure::GhFailure;
use crate::gates::{ci_of_checks, pending_checks};
use crate::probe::dropped_search_string;
use crate::query::{nodes_of, obj_of, str_of};
use crate::reply_error::ReplyError;
use crate::reviewers::{author_of, check_of, threads_of};
use ob_forge::REVIEW_PAGE_SIZE;
use ob_time::parse_utc;

/// A review request PR's fields. `review-requested:<me>` matches me and my teams, so `reviewRequests` tells them apart.
pub(crate) const REVIEW_FIELDS: &str = r"
  number title url isDraft updatedAt mergeable reviewDecision headRefOid headRefName baseRefName isCrossRepository
  body closingIssuesReferences(first: 10) { nodes { number repository { nameWithOwner } } }
  author { login }
  repository { nameWithOwner }
  reviewRequests(first: 20) { nodes { requestedReviewer {
    __typename
    ... on User { login }
    ... on Bot { login }
    ... on Team { slug organization { login } }
  } } }
  latestReviews(first: 20) { nodes { author { login } state submittedAt url commit { oid } } }
  opinions: reviews(last: 100, states: [APPROVED, CHANGES_REQUESTED, DISMISSED]) { nodes { viewerDidAuthor state commit { oid } } }
  comments(last: 30) { nodes { author { login } body createdAt url } }
  reviewThreads(first: 100) { nodes { isResolved comments(first: 1) { nodes { author { __typename login } } } } }
  commits(last: 1) { nodes { commit { statusCheckRollup {
    state
    contexts(first: 50) { pageInfo { hasNextPage } nodes {
      __typename
      ... on CheckRun { name status conclusion detailsUrl }
      ... on StatusContext { context state targetUrl }
    } }
  } } } }";

/// The details of review requests, by node id.
#[must_use]
pub fn review_detail_query() -> String {
    format!(
        "query($ids: [ID!]!) {{ rateLimit {{ cost remaining resetAt }} nodes(ids: $ids) {{ ... on PullRequest {{{REVIEW_FIELDS} }} }} }}"
    )
}

/// Whether `me` is named directly, and the teams (`org/slug`) that are.
fn requested_of(node: &Value, me: &str) -> (bool, Vec<String>) {
    let reviewers: Vec<&Value> = nodes_of(node.get("reviewRequests"))
        .into_iter()
        .filter_map(|node| obj_of(node, "requestedReviewer"))
        .collect();
    let me = me.to_lowercase();
    let direct = reviewers
        .iter()
        .any(|node| str_of(node, "login").is_some_and(|login| login.to_lowercase() == me));
    let teams = reviewers
        .iter()
        .filter_map(|review| {
            let slug = str_of(review, "slug").filter(|text| !text.is_empty())?;
            let org = obj_of(review, "organization")
                .and_then(|owner| str_of(owner, "login"))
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

fn my_opinion(node: &Value) -> Option<&Value> {
    node.pointer("/opinions/nodes")?
        .as_array()?
        .iter()
        .rfind(|review| review.get("viewerDidAuthor").and_then(Value::as_bool) == Some(true))
}

fn reapproval_of(node: &Value) -> Option<Value> {
    let review = my_opinion(node)?;
    let commit = obj_of(review, "commit").and_then(|node| str_of(node, "oid"))?;
    let dismissed = match str_of(review, "state")? {
        "DISMISSED" => true,
        "APPROVED" if str_of(node, "headRefOid") != Some(commit) => false,
        _ => return None,
    };
    Some(serde_json::json!({ "commit": commit, "dismissed": dismissed }))
}

fn insert_approvals(row: &mut Map<String, Value>, node: &Value) {
    if let Some(reapproval) = reapproval_of(node) {
        row.insert("reapproval".into(), reapproval);
    }
    let reviews = reviews_of(node);
    if !reviews.is_empty() {
        row.insert("reviews".into(), Value::Array(reviews));
    }
}

fn view_of(bots: Bots, node: &Value, checks: Vec<Check>) -> ReviewerView {
    ReviewerView {
        review_requests: nodes_of(node.get("reviewRequests"))
            .into_iter()
            .filter_map(|node| obj_of(node, "requestedReviewer"))
            .filter_map(|node| str_of(node, "login").filter(|login| !login.is_empty()))
            .map(|login| Request {
                login: Some(login.to_owned()),
                name: None,
            })
            .collect(),
        latest_reviews: nodes_of(node.get("latestReviews"))
            .into_iter()
            .map(|review| Review {
                author: author_of(review),
                state: own(review, "state"),
                submitted_at: own(review, "submittedAt"),
                url: own(review, "url"),
            })
            .collect(),
        comments: nodes_of(node.get("comments"))
            .into_iter()
            .map(|comment| Comment {
                author: author_of(comment),
                body: own(comment, "body"),
                created_at: own(comment, "createdAt"),
                url: own(comment, "url"),
            })
            .collect(),
        checks,
        unresolved: bots
            .count_threads(&threads_of(node.get("reviewThreads")))
            .unresolved,
    }
}

fn truthy(node: &Value, key: &str) -> Option<String> {
    own(node, key).filter(|text| !text.is_empty())
}

/// Copy each `from` key of `node` that exists to the row under its `to` name.
fn copy_present(row: &mut Map<String, Value>, node: &Value, pairs: &[(&str, &str)]) {
    for (from, to) in pairs {
        if let Some(value) = node.get(*from) {
            row.insert((*to).into(), value.clone());
        }
    }
}

/// Copy each `from` key of `node` that holds a non-empty text to the row under its `to` name.
fn copy_truthy(row: &mut Map<String, Value>, node: &Value, pairs: &[(&str, &str)]) {
    for (from, to) in pairs {
        if let Some(value) = truthy(node, from) {
            row.insert((*to).into(), value.into());
        }
    }
}

/// Whether the check contexts were cut short by paging.
fn checks_cut(contexts: Option<&Value>) -> bool {
    contexts
        .and_then(|node| obj_of(node, "pageInfo"))
        .and_then(|page_info| page_info.get("hasNextPage"))
        == Some(&Value::Bool(true))
}

/// One search result as a row.
#[must_use]
pub(crate) fn row_from_node(bots: Bots, node: &Value, me: &str) -> Value {
    let (asked_me, teams) = requested_of(node, me);
    let rollup = node.pointer("/commits/nodes/0/commit/statusCheckRollup");
    let contexts = rollup.and_then(|node| node.get("contexts"));
    let view = view_of(
        bots,
        node,
        nodes_of(contexts).into_iter().map(check_of).collect(),
    );
    let url = str_of(node, "url").unwrap_or("");
    let direct = asked_me || teams.is_empty();
    let mut row = Map::new();
    row.insert(
        "repo".into(),
        obj_of(node, "repository")
            .and_then(|node| str_of(node, "nameWithOwner"))
            .unwrap_or("")
            .into(),
    );
    copy_present(
        &mut row,
        node,
        &[("number", "number"), ("title", "title"), ("url", "url")],
    );
    row.insert(
        "author".into(),
        obj_of(node, "author")
            .and_then(|author| str_of(author, "login"))
            .unwrap_or("")
            .into(),
    );
    copy_present(
        &mut row,
        node,
        &[("isDraft", "draft"), ("updatedAt", "updatedAt")],
    );
    let state = rollup.and_then(|node| str_of(node, "state"));
    let ci = ci_of_checks(bots, state, &view.checks);
    row.insert("ci".into(), ci.into());
    row.insert(
        "bots".into(),
        Value::Array(bots.statuses(&view, url, Timestamp::now())),
    );
    row.insert(
        "group".into(),
        if direct { "direct" } else { "team" }.into(),
    );
    copy_truthy(&mut row, node, &[("headRefOid", "head")]);
    if checks_cut(contexts) {
        row.insert("checksCut".into(), true.into());
    }
    if ci == "pending" && state == Some("PENDING") {
        row.insert("pending".into(), pending_checks(bots, &view.checks).into());
    }
    copy_truthy(
        &mut row,
        node,
        &[
            ("mergeable", "mergeable"),
            ("headRefName", "branch"),
            ("baseRefName", "base"),
        ],
    );
    if node
        .get("isCrossRepository")
        .is_some_and(|value| !matches!(value, Value::Null | Value::Bool(false)))
    {
        row.insert("crossRepo".into(), true.into());
    }
    copy_truthy(&mut row, node, &[("reviewDecision", "decision")]);
    if !direct {
        row.insert("via".into(), teams.join(", ").into());
    }
    let threads = bots.count_threads(&threads_of(node.get("reviewThreads")));
    for (key, count) in [("humanThreads", threads.human), ("botThreads", threads.bot)] {
        if count > 0 {
            row.insert(key.into(), count.into());
        }
    }
    insert_approvals(&mut row, node);
    if let Some(found) = node.as_object() {
        insert_refs(&mut row, found);
    }
    Value::Object(row)
}

/// Each reviewer's latest review as a row keeps it: who, what they said, when, and the commit reviewed (for decorators).
fn reviews_of(node: &Value) -> Vec<Value> {
    nodes_of(node.get("latestReviews"))
        .into_iter()
        .map(|review_node| {
            let mut review = Map::new();
            review.insert(
                "author".into(),
                obj_of(review_node, "author")
                    .and_then(|author| str_of(author, "login"))
                    .unwrap_or("")
                    .into(),
            );
            review.insert(
                "state".into(),
                str_of(review_node, "state").unwrap_or("").into(),
            );
            if let Some(at) = str_of(review_node, "submittedAt").filter(|text| !text.is_empty()) {
                review.insert("submittedAt".into(), at.into());
            }
            if let Some(oid) = obj_of(review_node, "commit")
                .and_then(|node| str_of(node, "oid"))
                .filter(|text| !text.is_empty())
            {
                review.insert("commit".into(), oid.into());
            }
            Value::Object(review)
        })
        .collect()
}

/// Rows from one detail reply; a node that is not a PR with a number and a repository is skipped.
fn rows_from_reviews(bots: Bots, reply: &Value, me: &str) -> Result<Vec<Value>, ReplyError> {
    let Some(nodes) = reply.pointer("/data/nodes").and_then(Value::as_array) else {
        return Err(ReplyError::first_or(reply, ReplyError::NoPullRequests));
    };
    Ok(nodes
        .iter()
        .filter(|node| node.get("number").is_some_and(Value::is_number))
        .filter(|node| node.get("repository").is_some_and(Value::is_object))
        .map(|node| row_from_node(bots, node, me))
        .collect())
}

const fn failed(source: GhError) -> GhFailure {
    GhFailure::Query { step: "", source }
}

/// The rows of the PRs with `ids`, a page at a time.
async fn read_details<Gql: GraphQl>(
    bots: Bots,
    gql: &Gql,
    ids: &[String],
    login: &str,
    forced: bool,
) -> Result<Vec<Value>, GhFailure> {
    let query = review_detail_query();
    let mut rows = Vec::with_capacity(ids.len());
    for page in ids.chunks(REVIEW_PAGE_SIZE) {
        let reply = gql
            .query(&query, &serde_json::json!({ "ids": page }), forced)
            .await
            .map_err(failed)?;
        rows.extend(rows_from_reviews(bots, &reply, login)?);
    }
    Ok(rows)
}

/// Rows deduplicated by URL (a PR in two owners' searches), newest update first. A row with no readable time sorts last.
#[must_use]
pub(crate) fn merge_rows(lists: Vec<Vec<Value>>) -> Vec<Value> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut rows: Vec<Value> = Vec::new();
    for row in lists.into_iter().flatten() {
        let url = str_of(&row, "url").unwrap_or("").to_owned();
        if let Some(slot) = at.get(&url).copied().and_then(|index| rows.get_mut(index)) {
            *slot = row;
        } else {
            at.insert(url, rows.len());
            rows.push(row);
        }
    }
    let time = |node: &Value| {
        str_of(node, "updatedAt")
            .and_then(parse_utc)
            .map(i128::from)
    };
    rows.sort_by_key(|row| std::cmp::Reverse(time(row).unwrap_or(i128::MIN)));
    rows
}

/// Keep only rows in `orgs` (`owner/name`); no orgs means every owner.
#[must_use]
pub(crate) fn filter_orgs(rows: Vec<Value>, orgs: &[String]) -> Vec<Value> {
    if orgs.is_empty() {
        return rows;
    }
    let prefixes: Vec<String> = orgs
        .iter()
        .map(|owner| format!("{}/", owner.to_lowercase()))
        .collect();
    rows.into_iter()
        .filter(|review| {
            let repo = str_of(review, "repo").unwrap_or("").to_lowercase();
            prefixes.iter().any(|part| repo.starts_with(part.as_str()))
        })
        .collect()
}

/// Whose review requests one read is for.
#[derive(Debug, Clone, Copy)]
pub struct ReviewRead<'a> {
    /// The owners searched (none: every owner).
    pub orgs: &'a [String],
    /// The page size of each dismissed-approval search, in `orgs` order.
    pub page_sizes: &'a [usize],
    /// Your login.
    pub login: &'a str,
    /// Whether the read goes past a pause.
    pub forced: bool,
}

/// My review requests: the rows `reuse` keeps, the details of those it does not, and my dismissed approvals,
/// searched per owner in `orgs` (none: one search over all), sized by `page_sizes` in the same order.
///
/// # Errors
/// The failure of a read.
pub async fn read_reviews<Gql: GraphQl>(
    bots: Bots,
    gql: &Gql,
    ReviewRead {
        orgs,
        page_sizes,
        login,
        forced,
    }: ReviewRead<'_>,
    reuse: Reuse,
) -> Result<Vec<Value>, GhFailure> {
    let owners: Vec<Option<&str>> = if orgs.is_empty() {
        vec![None]
    } else {
        orgs.iter().map(|org| Some(org.as_str())).collect()
    };
    let mut lists = Vec::with_capacity(owners.len().saturating_add(2));
    for (index, org) in owners.into_iter().enumerate() {
        let size = page_sizes.get(index).copied().unwrap_or(REVIEW_PAGE_SIZE);
        let dropped = read_dropped((bots, gql), login, org, size, forced).await;
        lists.push(dropped.unwrap_or_default());
    }
    lists.push(reuse.kept);
    lists.push(read_details(bots, gql, &reuse.ids, login, forced).await?);
    let mut rows = filter_orgs(merge_rows(lists), orgs);
    add_linked(bots, gql, &mut rows, forced).await;
    Ok(rows)
}

async fn read_dropped<Gql: GraphQl>(
    (bots, gql): (Bots, &Gql),
    login: &str,
    org: Option<&str>,
    size: usize,
    forced: bool,
) -> Result<Vec<Value>, GhFailure> {
    let vars = serde_json::json!({ "q": dropped_search_string(login, org) });
    let found = gql
        .query(&dropped_query(size), &vars, forced)
        .await
        .map_err(failed)?;
    let ids: Vec<&Value> = found
        .pointer("/data/search/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|node| {
            my_opinion(node).and_then(|found| str_of(found, "state")) == Some("DISMISSED")
        })
        .filter_map(|node| node.get("id"))
        .collect();
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let reply = gql
        .query(
            &review_detail_query(),
            &serde_json::json!({ "ids": ids }),
            forced,
        )
        .await
        .map_err(failed)?;
    Ok(reply
        .pointer("/data/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|node| node.get("number").is_some_and(Value::is_number))
        .map(|node| {
            let mut row = row_from_node(bots, node, login);
            if let Some(row) = row.as_object_mut() {
                row.insert("reviewRequested".into(), false.into());
            }
            row
        })
        .collect())
}

fn dropped_query(page_size: usize) -> String {
    format!(
        "query($q: String!) {{ search(query: $q, type: ISSUE, first: {page_size}) {{ nodes {{ ... on PullRequest {{ id opinions: reviews(last: 100, states: [APPROVED, CHANGES_REQUESTED, DISMISSED]) {{ nodes {{ viewerDidAuthor state }} }} }} }} }} }}"
    )
}

async fn add_linked<Gql: GraphQl>(bots: Bots, gql: &Gql, rows: &mut [Value], forced: bool) {
    let mut lookup = Lookup::new(rows);
    let none = Value::Object(Map::new());
    while let Some(query) = lookup.query() {
        let reply = gql.query(&query, &none, forced).await.unwrap_or_default();
        lookup.read(&reply);
    }
    lookup.attach(rows, &|node| checks_of_node(bots, node));
}

fn checks_of_node(bots: Bots, node: &Value) -> (String, Vec<String>) {
    let rollup = node.pointer("/commits/nodes/0/commit/statusCheckRollup");
    let checks: Vec<Check> = nodes_of(rollup.and_then(|node| node.get("contexts")))
        .into_iter()
        .map(check_of)
        .collect();
    let state = rollup.and_then(|node| str_of(node, "state"));
    let ci = ci_of_checks(bots, state, &checks).to_owned();
    let pending = if ci == "pending" && state == Some("PENDING") {
        pending_checks(bots, &checks)
    } else {
        Vec::new()
    };
    (ci, pending)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Scripted(std::sync::Mutex<Vec<Value>>);

    impl GraphQl for Scripted {
        fn query(
            &self,
            _: &str,
            _: &Value,
            _: bool,
        ) -> impl Future<Output = Result<Value, GhError>> + Send {
            let mut replies = self
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            std::future::ready(Ok(replies.pop().unwrap_or_default()))
        }
    }

    #[tokio::test]
    async fn a_listed_review_carries_the_prs_of_its_item_with_their_ci() {
        let linked = serde_json::json!({
            "number": 3, "url": "w", "state": "OPEN", "body": "Refs acme/api#2",
            "repository": { "nameWithOwner": "acme/web" },
            "commits": { "nodes": [{ "commit": { "statusCheckRollup": { "state": "FAILURE" } } }] }
        });
        let current = serde_json::json!({ "data": { "nodes": [{
            "number": 1, "url": "a", "body": "Closes #2",
            "repository": { "nameWithOwner": "acme/api" }
        }] } });
        let found = serde_json::json!({ "data": { "i0": { "issueOrPullRequest": {
            "timelineItems": { "nodes": [{ "source": linked }] }
        } } } });
        let details = serde_json::json!({ "data": { "d0": { "issueOrPullRequest": linked } } });
        let dropped = serde_json::json!({ "data": { "search": { "nodes": [] } } });
        let gql = Scripted(std::sync::Mutex::new(vec![
            details, found, current, dropped,
        ]));
        let reuse = Reuse {
            kept: Vec::new(),
            ids: vec!["a".to_owned()],
        };

        let rows = read_reviews(
            crate::testkit_bots::BOTS,
            &gql,
            ReviewRead {
                orgs: &[],
                page_sizes: &[],
                login: "me",
                forced: false,
            },
            reuse,
        )
        .await
        .unwrap_or_default();

        assert_eq!(rows[0]["linked"][0]["repo"], "acme/web");
        assert_eq!(rows[0]["linked"][0]["ci"], "failure");
    }

    #[rstest::rstest]
    #[case::pushed_after_my_approval("APPROVED", "old", Some(false))]
    #[case::approval_dismissed("DISMISSED", "old", Some(true))]
    #[case::approval_still_current("APPROVED", "new", None)]
    #[case::asked_for_changes("CHANGES_REQUESTED", "old", None)]
    fn a_row_says_why_it_needs_approval_again(
        #[case] state: &str,
        #[case] commit: &str,
        #[case] dismissed: Option<bool>,
    ) {
        let node = serde_json::json!({
            "number": 1, "repository": { "nameWithOwner": "acme/api" }, "headRefOid": "new",
            "opinions": { "nodes": [
                { "viewerDidAuthor": true, "state": state, "commit": { "oid": commit } },
                { "viewerDidAuthor": false, "state": "DISMISSED", "commit": { "oid": "other" } }
            ] }
        });

        let row = row_from_node(crate::testkit_bots::BOTS, &node, "me");

        assert_eq!(row["reapproval"]["dismissed"].as_bool(), dismissed);
    }

    #[tokio::test]
    async fn a_dropped_approval_is_listed_though_no_review_is_requested() {
        let opinion = |state: &str| {
            serde_json::json!({ "nodes": [
                { "viewerDidAuthor": true, "state": state, "commit": { "oid": "old" } }
            ] })
        };
        let reviewed = serde_json::json!({ "data": { "search": { "nodes": [
            { "id": "a", "opinions": opinion("DISMISSED") },
            { "id": "b", "opinions": opinion("APPROVED") }
        ] } } });
        let details = serde_json::json!({ "data": { "nodes": [{
            "number": 4, "url": "u", "repository": { "nameWithOwner": "acme/api" },
            "headRefOid": "new",
            "opinions": opinion("DISMISSED")
        }] } });
        let gql = Scripted(std::sync::Mutex::new(vec![details, reviewed]));

        let rows = read_reviews(
            crate::testkit_bots::BOTS,
            &gql,
            ReviewRead {
                orgs: &[],
                page_sizes: &[],
                login: "me",
                forced: false,
            },
            Reuse::default(),
        )
        .await
        .unwrap_or_default();

        assert_eq!(rows[0]["reviewRequested"], false);
        assert_eq!(rows[0]["reapproval"]["commit"], "old");
    }

    #[test]
    fn a_row_carries_the_items_and_dependencies_its_body_names() {
        let node = serde_json::json!({
            "number": 1, "repository": { "nameWithOwner": "acme/api" },
            "body": "Closes #2\nDepends on acme/web#3"
        });

        let row = row_from_node(crate::testkit_bots::BOTS, &node, "me");

        assert_eq!(row["items"], serde_json::json!(["acme/api#2"]));
        assert_eq!(row["after"], serde_json::json!(["acme/web#3"]));
    }
}
