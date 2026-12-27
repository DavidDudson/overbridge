//! "My PRs" rows from the full read's GraphQL nodes: JSON built key by key in fixed order, empties omitted (row tests compare serialized text).

use serde_json::{Map, Value, json};

use ob_prlist::{JobState, is_rabbit_check, job_counts};

use crate::gates::{ci_of_checks, failing_checks, pending_checks};
use crate::query::{nodes_of, obj_of, str_of};
use crate::reviewers::{
    Author, Check, Comment, Request, Review, ReviewerView, Thread, count_bot_unresolved,
    count_human_unresolved, count_unresolved, reviewer_statuses,
};

/// A PR node as the rows read it (what `gh pr view --json ...` would have printed).
#[derive(Debug, Clone, Default)]
pub struct PrView {
    /// What the reviewer statuses read.
    pub reviewer: ReviewerView,
    /// GitHub's `mergeStateStatus`.
    pub merge_state_status: Option<String>,
    /// Unresolved threads people opened.
    pub human_unresolved: usize,
    /// Unresolved threads bots opened.
    pub bot_unresolved: usize,
    /// The head commit.
    pub head_ref_oid: Option<String>,
    /// When the head was last pushed, as near as the reply shows.
    pub head_pushed_at: Option<String>,
}

/// `s` without control characters, so API text cannot move the cursor or spoof a row on the tty.
#[must_use]
pub(crate) fn strip_control(text: &str) -> String {
    text.chars()
        .filter(|check| !matches!(u32::from(*check), 0..=0x1f | 0x7f..=0x9f))
        .collect()
}

fn own(node: &Value, key: &str) -> Option<String> {
    str_of(node, key).map(str::to_owned)
}

/// The head commit of a reply node (the query asks for the last one).
fn head_commit(node: &Value) -> Option<&Value> {
    nodes_of(node.get("commits"))
        .first()
        .and_then(|node| obj_of(node, "commit"))
}

/// The head commit's check contexts connection.
fn contexts(node: &Value) -> Option<&Value> {
    head_commit(node)
        .and_then(|node| obj_of(node, "statusCheckRollup"))
        .and_then(|node| node.get("contexts"))
}

/// The row's job counts, `CodeRabbit`'s checks left out.
fn jobs_of(checks: &[Check]) -> Option<Value> {
    job_counts(checks.iter().filter_map(|check| {
        let name = check
            .name
            .as_deref()
            .or(check.context.as_deref())
            .unwrap_or("");

        (!is_rabbit_check(name)).then(|| {
            JobState::of(
                check.status.as_deref(),
                check.conclusion.as_deref(),
                check.state.as_deref(),
            )
        })?
    }))
}

/// Whether the head's check list stopped at the query's page.
#[must_use]
pub fn checks_cut(node: &Value) -> bool {
    contexts(node)
        .and_then(|node| obj_of(node, "pageInfo"))
        .and_then(|page_info| page_info.get("hasNextPage"))
        == Some(&Value::Bool(true))
}

/// GitHub's own rollup state for the PR's last commit.
fn rollup_state(node: &Value) -> Option<&str> {
    node.pointer("/commits/nodes/0/commit/statusCheckRollup/state")
        .and_then(Value::as_str)
}

/// When the head was last pushed: its commit time, or the first check run on it when that is later.
fn head_pushed_at(node: &Value, checks: &[Check]) -> Option<String> {
    let committed = head_commit(node)
        .and_then(|node| str_of(node, "committedDate"))
        .filter(|text| !text.is_empty());
    let first_check = checks
        .iter()
        .filter_map(|check| check.started_at.as_deref())
        .filter(|text| !text.is_empty())
        .min();
    [committed, first_check]
        .into_iter()
        .flatten()
        .max()
        .map(str::to_owned)
}

/// One reply node as the rows read the PR.
#[must_use]
pub(crate) fn map_pr(node: &Value) -> PrView {
    let checks: Vec<Check> = nodes_of(contexts(node))
        .into_iter()
        .map(Check::of)
        .collect();
    let threads = Thread::all(node.get("reviewThreads"));
    let review_requests = nodes_of(node.get("reviewRequests"))
        .into_iter()
        .filter_map(|node| obj_of(node, "requestedReviewer"))
        .map(|request| Request {
            login: own(request, "login"),
            name: own(request, "name"),
        })
        .collect();
    let latest_reviews = nodes_of(node.get("latestReviews"))
        .into_iter()
        .map(|review| Review {
            author: Author::of(review),
            state: own(review, "state"),
            submitted_at: own(review, "submittedAt"),
            url: own(review, "url"),
        })
        .collect();
    let comments = nodes_of(node.get("comments"))
        .into_iter()
        .map(|comment| Comment {
            author: Author::of(comment),
            body: own(comment, "body"),
            created_at: own(comment, "createdAt"),
            url: own(comment, "url"),
        })
        .collect();
    PrView {
        merge_state_status: own(node, "mergeStateStatus"),
        human_unresolved: count_human_unresolved(&threads),
        bot_unresolved: count_bot_unresolved(&threads),
        head_ref_oid: own(node, "headRefOid"),
        head_pushed_at: head_pushed_at(node, &checks),
        reviewer: ReviewerView {
            review_requests,
            latest_reviews,
            comments,
            unresolved: count_unresolved(&threads),
            checks,
        },
    }
}

/// Each bot login's newest review or comment time on the PR. Only GitHub's own app accounts count: a person can pick any login.
#[must_use]
pub(crate) fn activity_of(view: &PrView) -> Map<String, Value> {
    let reviews = view
        .reviewer
        .latest_reviews
        .iter()
        .map(|review| (&review.author, review.submitted_at.as_deref()));
    let comments = view
        .reviewer
        .comments
        .iter()
        .filter(|check| !is_rabbit_check(check.author.login.as_deref().unwrap_or("")))
        .map(|check| (&check.author, check.created_at.as_deref()));
    let mut events: Vec<(&str, &str)> = reviews
        .chain(comments)
        .filter_map(|(who, at)| {
            let login = who.login.as_deref().filter(|line| !line.is_empty())?;
            let at = at.filter(|text| !text.is_empty())?;
            (who.kind.as_deref() == Some("Bot")).then_some((login, at))
        })
        .collect();
    // oldest first, so each login keeps its newest time
    events.sort_by(|left, right| left.1.cmp(right.1));
    let mut out = Map::new();
    for (login, at) in events {
        out.insert(login.to_owned(), at.into());
    }
    out
}

fn identity(node: &Value, number: &Value, url: &str) -> Map<String, Value> {
    let clean = |text: Option<&str>| strip_control(text.unwrap_or(""));
    let mut row = Map::new();
    row.insert(
        "repo".into(),
        clean(obj_of(node, "repository").and_then(|node| str_of(node, "nameWithOwner"))).into(),
    );
    row.insert("number".into(), number.clone());
    row.insert("title".into(), clean(str_of(node, "title")).into());
    row.insert("url".into(), url.into());
    row.insert(
        "author".into(),
        clean(obj_of(node, "author").and_then(|author| str_of(author, "login"))).into(),
    );
    row
}

fn number_of(node: &Value) -> Option<&Value> {
    node.get("number").filter(|node| node.is_number())
}

fn is_true(node: &Value, key: &str) -> bool {
    node.get(key) == Some(&Value::Bool(true))
}

/// One search node as a row; a node with no URL or number (GitHub returned it null or as another type) has none.
#[must_use]
pub(crate) fn open_row_of(node: &Value) -> Option<Value> {
    let url = str_of(node, "url")?;
    let number = number_of(node)?;
    let view = map_pr(node);
    let mut row = identity(node, number, url);
    row.insert("draft".into(), is_true(node, "isDraft").into());
    row.insert(
        "updatedAt".into(),
        str_of(node, "updatedAt").unwrap_or("").into(),
    );
    let ci = ci_of_checks(rollup_state(node), &view.reviewer.checks);
    row.insert("ci".into(), ci.into());
    row.insert(
        "decision".into(),
        str_of(node, "reviewDecision").unwrap_or("").into(),
    );
    row.insert(
        "bots".into(),
        Value::Array(reviewer_statuses(&view.reviewer, url)),
    );
    let mut put = |key: &str, value: Option<Value>| {
        if let Some(present) = value {
            row.insert(key.into(), present);
        }
    };
    let text = |field: &Option<String>| {
        field
            .as_ref()
            .filter(|text| !text.is_empty())
            .map(|text| json!(text))
    };
    let count = |size: usize| (size > 0).then(|| json!(size));
    let flag = |on: bool| on.then(|| json!(true));
    put("mergeState", text(&view.merge_state_status));
    let failing = failing_checks(&view.reviewer.checks);
    put("failing", (!failing.is_empty()).then(|| json!(failing)));
    put(
        "pending",
        (ci == "pending" && rollup_state(node) == Some("PENDING"))
            .then(|| json!(pending_checks(&view.reviewer.checks))),
    );
    put("jobs", jobs_of(&view.reviewer.checks));
    put("humanThreads", count(view.human_unresolved));
    put("botThreads", count(view.bot_unresolved));
    put("branch", text(&own(node, "headRefName")));
    put("base", text(&own(node, "baseRefName")));
    put(
        "parentMerged",
        merged_parent(node).map(|parent| json!(parent)),
    );
    put("crossRepo", flag(is_true(node, "isCrossRepository")));
    put(
        "reviewRequested",
        flag(!view.reviewer.review_requests.is_empty()),
    );
    put("queued", flag(is_true(node, "isInMergeQueue")));
    put(
        "autoMerge",
        flag(node.get("autoMergeRequest").is_some_and(Value::is_object)),
    );
    put(
        "mergeable",
        own(node, "mergeable").map(|mergeable| json!(mergeable)),
    );
    put("head", text(&view.head_ref_oid));
    put("headPushedAt", text(&view.head_pushed_at));
    put("checksCut", flag(checks_cut(node)));
    let activity = activity_of(&view);
    put(
        "activity",
        (!activity.is_empty()).then_some(Value::Object(activity)),
    );
    Some(Value::Object(row))
}

/// The merged PR whose head is this one's base, when that branch is not the default one: nothing carries this PR's
/// changes further until it is retargeted. A newer PR from the branch means it is in use again.
fn merged_parent(node: &Value) -> Option<u64> {
    let base = node.get("baseRefName")?.as_str()?;
    let trunk = node
        .pointer("/repository/defaultBranchRef/name")?
        .as_str()?;
    let parent = node.pointer("/baseRef/associatedPullRequests/nodes/0")?;
    let stranded = base != trunk && str_of(parent, "state") == Some("MERGED");

    parent.get("number")?.as_u64().filter(|_| stranded)
}

/// A recently merged PR as a row; only its identity and merge time are read.
#[must_use]
pub(crate) fn merged_row_of(node: &Value) -> Option<Value> {
    let url = str_of(node, "url")?;
    let number = number_of(node)?;
    if str_of(node, "state") != Some("MERGED") {
        return None;
    }
    let mut row = identity(node, number, url);
    row.insert("draft".into(), false.into());
    let at = str_of(node, "mergedAt")
        .or_else(|| str_of(node, "updatedAt"))
        .unwrap_or("");
    row.insert("updatedAt".into(), at.into());
    row.insert("merged".into(), true.into());
    Some(Value::Object(row))
}

#[cfg(test)]
mod tests {
    #[rstest::rstest]
    #[case::merged_parent("parent", "MERGED", Some(3100))]
    #[case::open_parent("parent", "OPEN", None)]
    #[case::default_base("main", "MERGED", None)]
    fn a_pr_on_a_merged_branch_names_its_parent(
        #[case] base: &str,
        #[case] state: &str,
        #[case] expected: Option<u64>,
    ) {
        let node = serde_json::json!({
            "baseRefName": base,
            "repository": { "defaultBranchRef": { "name": "main" } },
            "baseRef": { "associatedPullRequests": { "nodes": [{ "number": 3100, "state": state }] } },
        });

        assert_eq!(merged_parent(&node), expected);
    }

    use serde_json::json;

    use super::*;
    use crate::pr_batch::settled;

    const LIMITED: &str = "<!-- This is an auto-generated comment: rate limited by coderabbit.ai -->\n> [!WARNING]\n> ## Review limit reached\n> **Next included review available in 59 minutes.**\n";

    fn node(rabbit: &Value, comments: &Value, rollup: &str) -> Value {
        json!({
            "url": "https://github.com/a/b/pull/7", "number": 7, "state": "OPEN", "mergeable": "MERGEABLE",
            "isDraft": false, "updatedAt": "2026-12-18T09:00:00Z", "reviewDecision": "",
            "commits": { "nodes": [{ "commit": { "committedDate": "2026-12-18T08:00:00Z", "statusCheckRollup": {
                "state": rollup,
                "contexts": { "pageInfo": { "hasNextPage": false }, "nodes": [
                    { "__typename": "CheckRun", "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS", "startedAt": "2026-12-18T08:01:00Z" },
                    rabbit
                ] } } } }] },
            "comments": { "nodes": comments },
        })
    }

    fn rabbit_comment() -> Value {
        json!({ "author": { "login": "coderabbitai", "__typename": "Bot" }, "body": LIMITED, "createdAt": "2026-12-18T09:10:00Z", "url": "c" })
    }

    #[test]
    fn a_rabbit_that_is_not_done_never_holds_a_pr() {
        let cases = [
            (
                "review in progress",
                json!({ "__typename": "CheckRun", "name": "CodeRabbit", "status": "IN_PROGRESS", "conclusion": null, "startedAt": "2026-12-18T09:15:00Z" }),
                json!([]),
                "PENDING",
            ),
            (
                "rate limited",
                json!({ "__typename": "CheckRun", "name": "CodeRabbit", "status": "COMPLETED", "conclusion": "NEUTRAL", "startedAt": "2026-12-18T09:10:00Z" }),
                json!([rabbit_comment()]),
                "SUCCESS",
            ),
            (
                "review failed",
                json!({ "__typename": "CheckRun", "name": "CodeRabbit", "status": "COMPLETED", "conclusion": "FAILURE", "startedAt": "2026-12-18T09:10:00Z" }),
                json!([]),
                "FAILURE",
            ),
        ];
        for (name, rabbit, comments, rollup) in cases {
            let pr = node(&rabbit, &comments, rollup);
            let row = open_row_of(&pr).unwrap_or_default();
            assert_eq!(row["ci"], "success", "{name}: ci");
            assert_eq!(row.get("pending"), None, "{name}: pending list");
            assert_eq!(row.get("failing"), None, "{name}: failing list");
            assert_eq!(row.get("activity"), None, "{name}: wakes the watch");
            assert!(settled(&pr), "{name}: settled");
        }
    }

    #[test]
    fn the_rate_limit_still_shows_as_a_badge() {
        let rabbit = json!({ "__typename": "CheckRun", "name": "CodeRabbit", "status": "COMPLETED", "conclusion": "NEUTRAL", "startedAt": "2026-12-18T09:10:00Z" });
        let row =
            open_row_of(&node(&rabbit, &json!([rabbit_comment()]), "SUCCESS")).unwrap_or_default();
        assert_eq!(row["bots"][1]["name"], "CodeRabbit");
        assert_eq!(row["bots"][1]["state"], "limited");
        assert_eq!(row["bots"][1]["detail"], "59m");
    }
}
