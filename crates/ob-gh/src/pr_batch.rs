//! The PR batch's query and replies: one GraphQL call per repo reads every PR asked for.
//!
//! Each PR is kept as the JSON view `GET /pr-checks` serves (`gh pr view --json` keys, fixed order) and whether
//! it is settled, which sets how long the reply is served.

use std::collections::BTreeMap;

use jiff::Timestamp;
use ob_prlist::Bots;
use serde_json::{Map, Value};

use crate::gates::{is_advisory, is_running};
use crate::prlist_read::PR_FRAGMENT;
use crate::query::{nodes_of, obj_of, str_of};
use crate::reply_error::ReplyError;
use crate::rows::{checks_cut, map_pr};

/// PRs per query: each asks for four connections of up to 100 nodes, so a larger repo is paged.
pub const PRS_PER_QUERY: usize = 20;

/// How long a repo's reply is served.
pub const PR_TTL_MS: u64 = 60_000;

/// How long it is served when every PR in it is settled and each caller's local HEAD matches its PR.
pub const PR_SETTLED_TTL_MS: u64 = 3 * 60_000;

/// The aliased query for `numbers` (`p<n>: pullRequest(number:<n>)`), with the call's cost in `rateLimit`.
#[must_use]
pub fn batch_query(numbers: &[u64]) -> String {
    let aliases: Vec<String> = numbers
        .iter()
        .map(|number| format!("p{number}:pullRequest(number:{number}){{...F}}"))
        .collect();

    format!(
        "query($owner:String!,$name:String!){{rateLimit{{cost remaining resetAt}} repository(owner:$owner,name:$name){{{}}}}} {PR_FRAGMENT}",
        aliases.join(" ")
    )
}

/// One PR of a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BatchPr {
    /// GitHub has no such PR, or the user cannot see it.
    Missing,
    /// The reply cut its threads, checks, comments, reviews, requests or labels short: read it directly.
    Cut,
    /// The PR.
    View(Box<BatchView>),
}

/// A PR as served.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchView {
    /// The view JSON of `GET /pr-checks`.
    pub json: Value,
    /// Waiting on nothing that changes soon (see [`settled`]).
    pub settled: bool,
    /// The head commit.
    pub head: Option<String>,
    /// `{createdAt, mergedAt}` of a merged PR.
    pub merged: Option<Value>,
}

/// A parsed reply.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BatchReply {
    /// Each PR asked for.
    pub prs: BTreeMap<u64, BatchPr>,
    /// What the call cost in GraphQL points, as GitHub reported it.
    pub cost: Option<u64>,
}

fn text(node: &Value, key: &str) -> Option<Value> {
    str_of(node, key).map(Value::from)
}

fn put(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    if let Some(found) = value {
        map.insert(key.to_owned(), found);
    }
}

fn check_of(node: &Value) -> Value {
    let mut out = Map::new();
    for key in [
        "name",
        "context",
        "status",
        "conclusion",
        "state",
        "detailsUrl",
        "targetUrl",
        "startedAt",
        "completedAt",
    ] {
        put(&mut out, key, text(node, key));
    }
    let workflow = node
        .pointer("/checkSuite/workflowRun/workflow/name")
        .filter(|name| name.is_string());
    put(&mut out, "workflowName", workflow.cloned());
    Value::Object(out)
}

fn author_of(node: &Value) -> Value {
    let author = obj_of(node, "author");
    let mut out = Map::new();
    put(
        &mut out,
        "login",
        author.and_then(|found| text(found, "login")),
    );
    put(
        &mut out,
        "type",
        author.and_then(|found| text(found, "__typename")),
    );
    Value::Object(out)
}

fn review_of(node: &Value) -> Value {
    let mut out = Map::new();
    out.insert("author".into(), author_of(node));
    for key in ["state", "submittedAt", "url"] {
        put(&mut out, key, text(node, key));
    }
    Value::Object(out)
}

fn comment_of(node: &Value) -> Value {
    let mut out = Map::new();
    out.insert("author".into(), author_of(node));
    for key in ["body", "createdAt", "url"] {
        put(&mut out, key, text(node, key));
    }
    Value::Object(out)
}

fn request_of(node: &Value) -> Option<Value> {
    let reviewer = obj_of(node, "requestedReviewer")?;
    let mut out = Map::new();
    put(&mut out, "login", text(reviewer, "login"));
    put(&mut out, "name", text(reviewer, "name"));
    Some(Value::Object(out))
}

fn label_of(node: &Value) -> Option<Value> {
    let name = text(node, "name")?;
    let mut out = Map::new();
    out.insert("name".into(), name);
    Some(Value::Object(out))
}

fn cut_short(connection: Option<&Value>, flag: &str) -> bool {
    connection
        .and_then(|found| obj_of(found, "pageInfo"))
        .and_then(|info| info.get(flag))
        == Some(&Value::Bool(true))
}

/// A connection the query cut short: the counts and the reviewers' state would be short, so the PR is read the per-PR way.
fn truncated(node: &Value) -> bool {
    cut_short(node.get("reviewThreads"), "hasNextPage")
        || checks_cut(node)
        || cut_short(node.get("comments"), "hasPreviousPage")
        || cut_short(node.get("latestReviews"), "hasNextPage")
        || cut_short(node.get("reviewRequests"), "hasNextPage")
        || cut_short(node.get("labels"), "hasNextPage")
}

fn decision_of(node: &Value) -> Option<Value> {
    match node.get("reviewDecision") {
        Some(Value::Null) => Some(Value::from("")),
        Some(Value::String(found))
            if matches!(
                found.as_str(),
                "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | ""
            ) =>
        {
            Some(Value::from(found.as_str()))
        }
        _ => None,
    }
}

fn contexts_of(node: &Value) -> Vec<Value> {
    nodes_of(node.pointer("/commits/nodes/0/commit/statusCheckRollup/contexts"))
        .into_iter()
        .map(check_of)
        .collect()
}

fn list<'a>(node: &'a Value, key: &str) -> Vec<&'a Value> {
    nodes_of(node.get(key))
}

fn unresolved_json(bots: Bots, node: &Value) -> Value {
    let counts = map_pr(bots, node).reviewer.unresolved;
    Value::Object(
        bots.all()
            .filter_map(|bot| {
                let count = counts.of(bot);
                (count > 0).then(|| (bot.name.to_owned(), count.into()))
            })
            .collect(),
    )
}

/// One reply node as `gh pr view --json ...` would have printed that PR.
#[must_use]
pub(crate) fn view_json(bots: Bots, node: &Value) -> Value {
    let mapped = map_pr(bots, node);
    let mut out = Map::new();
    for key in ["url", "title"] {
        put(&mut out, key, text(node, key));
    }
    if let Some(draft) = node.get("isDraft").filter(|found| found.is_boolean()) {
        out.insert("isDraft".into(), draft.clone());
    }
    for key in ["updatedAt", "state", "headRefOid"] {
        put(&mut out, key, text(node, key));
    }
    put(
        &mut out,
        "headPushedAt",
        mapped.head_pushed_at.map(Value::from),
    );
    for key in ["mergeable", "mergeStateStatus"] {
        put(&mut out, key, text(node, key));
    }
    out.insert("statusCheckRollup".into(), Value::Array(contexts_of(node)));
    out.insert(
        "reviewRequests".into(),
        Value::Array(
            list(node, "reviewRequests")
                .into_iter()
                .filter_map(request_of)
                .collect(),
        ),
    );
    out.insert(
        "latestReviews".into(),
        Value::Array(
            list(node, "latestReviews")
                .into_iter()
                .map(review_of)
                .collect(),
        ),
    );
    out.insert(
        "comments".into(),
        Value::Array(list(node, "comments").into_iter().map(comment_of).collect()),
    );
    out.insert("unresolved".into(), unresolved_json(bots, node));
    out.insert("humanUnresolved".into(), mapped.human_unresolved.into());
    out.insert("botUnresolved".into(), mapped.bot_unresolved.into());
    put(&mut out, "reviewDecision", decision_of(node));
    out.insert(
        "labels".into(),
        Value::Array(
            list(node, "labels")
                .into_iter()
                .filter_map(label_of)
                .collect(),
        ),
    );
    if let Some(login) = obj_of(node, "author").and_then(|found| text(found, "login")) {
        let mut author = Map::new();
        author.insert("login".into(), login);
        out.insert("author".into(), Value::Object(author));
    }
    Value::Object(out)
}

/// Nothing the panel shows changes soon: closed or merged, or open with checks done, mergeability known and no bot review running.
#[must_use]
pub fn settled(bots: Bots, node: &Value) -> bool {
    if str_of(node, "state") != Some("OPEN") {
        return true;
    }
    let mapped = map_pr(bots, node);
    if str_of(node, "mergeable") == Some("UNKNOWN")
        || mapped
            .reviewer
            .checks
            .iter()
            .all(|check| is_advisory(bots, check))
        || mapped
            .reviewer
            .checks
            .iter()
            .any(|check| is_running(check) && !is_advisory(bots, check))
    {
        return false;
    }
    let url = str_of(node, "url").unwrap_or_default();

    !bots
        .statuses(&mapped.reviewer, url, Timestamp::now())
        .iter()
        .any(|status| {
            status
                .get("name")
                .and_then(Value::as_str)
                .and_then(|name| bots.named(name))
                .is_some_and(|bot| !bot.advisory)
                && status.get("state").and_then(Value::as_str) == Some("reviewing")
        })
}

fn held_of(bots: Bots, node: Option<&Value>) -> BatchPr {
    let Some(found) = node.filter(|found| found.is_object()) else {
        return BatchPr::Missing;
    };
    if truncated(found) {
        return BatchPr::Cut;
    }

    BatchPr::View(Box::new(BatchView {
        json: view_json(bots, found),
        settled: settled(bots, found),
        head: str_of(found, "headRefOid").map(str::to_owned),
        merged: merged_times(found),
    }))
}

fn merged_times(node: &Value) -> Option<Value> {
    let merged = text(node, "mergedAt")?;
    let mut out = Map::new();
    put(&mut out, "createdAt", text(node, "createdAt"));
    out.insert("mergedAt".into(), merged);
    Some(Value::Object(out))
}

/// A reply read: each of `numbers` as held, and the call's cost.
///
/// # Errors
/// The reply has no repository, or an alias failed for a reason other than a missing PR: a transient fault is not cached as a deleted PR.
pub fn parse_batch(bots: Bots, reply: &Value, numbers: &[u64]) -> Result<BatchReply, ReplyError> {
    let errors: Vec<&Value> = reply
        .get("errors")
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |list| {
            list.iter().filter(|found| found.is_object()).collect()
        });
    let data = obj_of(reply, "data");
    let Some(repo) = data.and_then(|found| obj_of(found, "repository")) else {
        return Err(errors
            .first()
            .and_then(|first| str_of(first, "message"))
            .filter(|message| !message.is_empty())
            .map_or(ReplyError::NoRepository, |message| {
                ReplyError::GitHub(message.to_owned())
            }));
    };
    if let Some(failed) = errors
        .iter()
        .find(|error| str_of(error, "type") != Some("NOT_FOUND") && error_alias(error).is_some())
    {
        return Err(str_of(failed, "message").map_or_else(
            || ReplyError::Alias(error_alias(failed).unwrap_or_default()),
            |message| ReplyError::GitHub(message.to_owned()),
        ));
    }
    let prs = numbers
        .iter()
        .map(|number| (*number, held_of(bots, repo.get(format!("p{number}")))))
        .collect();
    let cost = data
        .and_then(|found| found.pointer("/rateLimit/cost"))
        .and_then(Value::as_u64);

    Ok(BatchReply { prs, cost })
}

/// The `p<n>` alias a GraphQL error names (`path[1]`, under `repository`).
fn error_alias(error: &Value) -> Option<String> {
    let alias = error.get("path")?.as_array()?.get(1)?.as_str()?;
    let digits = alias.strip_prefix('p')?;

    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| alias.to_owned())
}

/// The TTL for a repo's reply: longer once every PR in it is settled and no caller's local HEAD differs from its PR's head.
#[must_use]
pub fn ttl_for(held: Option<&BTreeMap<u64, BatchPr>>, heads: &BTreeMap<u64, String>) -> u64 {
    let Some(held) = held else {
        return PR_TTL_MS;
    };
    let settled_all = !held.is_empty()
        && held.values().all(|found| match found {
            BatchPr::Missing => true,
            BatchPr::Cut => false,
            BatchPr::View(view) => view.settled,
        });
    let heads_match = heads.iter().all(|(number, sha)| match held.get(number) {
        Some(BatchPr::View(view)) => view.head.as_deref() == Some(sha.as_str()),
        _ => false,
    });

    if settled_all && heads_match {
        PR_SETTLED_TTL_MS
    } else {
        PR_TTL_MS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn golden() -> Value {
        let text = include_str!("../tests/golden/pr-batch.json");
        serde_json::from_str(text).unwrap_or_default()
    }

    fn reply() -> Value {
        let text = include_str!("../tests/fixtures/pr-batch-reply.json");
        serde_json::from_str(text).unwrap_or_default()
    }

    const NUMBERS: [u64; 6] = [7, 8, 9, 10, 11, 12];

    fn parsed() -> BatchReply {
        parse_batch(crate::testkit_bots::BOTS, &reply(), &NUMBERS).unwrap_or_default()
    }

    #[test]
    fn only_a_merged_pr_carries_its_times() {
        let merged = serde_json::json!({ "createdAt": "2026-01-01T00:00:00Z", "mergedAt": "2026-01-02T00:00:00Z" });
        let open = serde_json::json!({ "createdAt": "2026-01-01T00:00:00Z", "mergedAt": null });

        assert_eq!(
            (merged_times(&merged), merged_times(&open)),
            (Some(merged.clone()), None)
        );
    }

    #[test]
    fn the_query_is_the_ts_one() {
        assert_eq!(
            batch_query(&[7, 8]),
            golden()["query"].as_str().unwrap_or_default()
        );
    }

    #[test]
    fn views_are_the_ts_views_and_a_cut_pr_is_left_out() {
        let mut served = Map::new();
        for (number, held) in parsed().prs {
            match held {
                BatchPr::Missing => {
                    served.insert(number.to_string(), Value::Null);
                }
                BatchPr::Cut => {}
                BatchPr::View(view) => {
                    served.insert(number.to_string(), view.json);
                }
            }
        }

        assert_eq!(Value::Object(served), golden()["parsed"]["prs"]);
        assert_eq!(parsed().cost, Some(1));
    }

    #[test]
    fn settledness_and_ttls_are_the_ts_ones() {
        let got = parsed().prs;
        let mut flags = Map::new();
        for (number, held) in &got {
            let flag = match held {
                BatchPr::Cut => Value::from("cut"),
                BatchPr::Missing => Value::from(true),
                BatchPr::View(view) => Value::from(view.settled),
            };
            flags.insert(number.to_string(), flag);
        }
        assert_eq!(Value::Object(flags.clone()), golden()["settled"]);

        let pick = |numbers: &[u64]| -> BTreeMap<u64, BatchPr> {
            numbers
                .iter()
                .filter_map(|number| got.get(number).map(|held| (*number, held.clone())))
                .collect()
        };
        let none = BTreeMap::new();
        let head =
            |number: u64, fill: char| BTreeMap::from([(number, fill.to_string().repeat(40))]);
        let want = &golden()["ttls"];
        let table = [
            ("none", ttl_for(None, &none)),
            ("settledOnly", ttl_for(Some(&pick(&[8, 9])), &none)),
            ("running", ttl_for(Some(&pick(&[7, 11])), &none)),
            ("headMismatch", ttl_for(Some(&pick(&[8])), &head(8, 'b'))),
            ("headMatch", ttl_for(Some(&pick(&[8])), &head(8, 'a'))),
        ];
        for (name, ttl) in table {
            assert_eq!(Value::from(ttl), want[name], "{name}");
        }
    }

    #[test]
    fn a_transient_alias_error_fails_the_call_but_a_missing_pr_does_not() {
        let missing = serde_json::json!({ "data": { "repository": { "p1": null } },
            "errors": [{ "type": "NOT_FOUND", "path": ["repository", "p1"], "message": "gone" }] });
        assert_eq!(
            parse_batch(crate::testkit_bots::BOTS, &missing, &[1]).map(|got| got.prs.len()),
            Ok(1)
        );

        let timeout = serde_json::json!({ "data": { "repository": { "p1": null } },
            "errors": [{ "type": "RESOURCE_LIMITS", "path": ["repository", "p1"], "message": "too big" }] });
        assert_eq!(
            parse_batch(crate::testkit_bots::BOTS, &timeout, &[1]),
            Err(ReplyError::GitHub("too big".to_owned()))
        );

        let none = serde_json::json!({ "errors": [{ "message": "Bad credentials" }] });
        assert_eq!(
            parse_batch(crate::testkit_bots::BOTS, &none, &[1]),
            Err(ReplyError::GitHub("Bad credentials".to_owned()))
        );
        assert_eq!(
            parse_batch(crate::testkit_bots::BOTS, &serde_json::json!({}), &[1]),
            Err(ReplyError::NoRepository)
        );
    }
}
