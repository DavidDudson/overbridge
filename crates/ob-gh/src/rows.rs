//! The "my PRs" list's rows, from the GraphQL nodes of the full read (port of `mapPr` in `src/pr-batch.ts` and `rowOf`,
//! `mergedRowOf` and `activityOf` in `src/prs-refresh.ts`). A row is a JSON object built key by key in the order the TypeScript row
//! has, leaving out what is empty, so it serializes to the same bytes.

use serde_json::{Map, Value, json};

use crate::gates::{ci_from_rollup, failing_checks, pending_checks};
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
pub fn strip_control(text: &str) -> String {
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
pub fn map_pr(node: &Value) -> PrView {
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
pub fn activity_of(view: &PrView) -> Map<String, Value> {
    let reviews = view
        .reviewer
        .latest_reviews
        .iter()
        .map(|review| (&review.author, review.submitted_at.as_deref()));
    let comments = view
        .reviewer
        .comments
        .iter()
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
pub fn open_row_of(node: &Value) -> Option<Value> {
    let url = str_of(node, "url")?;
    let number = number_of(node)?;
    let view = map_pr(node);
    let mut row = identity(node, number, url);
    row.insert("draft".into(), is_true(node, "isDraft").into());
    row.insert(
        "updatedAt".into(),
        str_of(node, "updatedAt").unwrap_or("").into(),
    );
    row.insert("ci".into(), ci_from_rollup(rollup_state(node)).into());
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
        (rollup_state(node) == Some("PENDING"))
            .then(|| json!(pending_checks(&view.reviewer.checks))),
    );
    put("humanThreads", count(view.human_unresolved));
    put("botThreads", count(view.bot_unresolved));
    put("branch", text(&own(node, "headRefName")));
    put("base", text(&own(node, "baseRefName")));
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

/// A recently merged PR as a row; only its identity and merge time are read.
#[must_use]
pub fn merged_row_of(node: &Value) -> Option<Value> {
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
