//! The GraphQL documents of the bulk read and the parsers of their replies (ports of `src/gh-bulk.ts`).

use serde_json::{Map, Value};

use crate::item::{COMMENTS_KEPT, ClosedBy, GhItem, ItemComment, ItemKind};

const LABELS: &str = "labels(first:20){nodes{name}}";
const COST: &str = "rateLimit{cost remaining resetAt}";
const ANY: &str = "__typename ...I ...P";

/// Items per query: every one asks for a few small connections, so a larger set is paged.
pub const ITEMS_PER_QUERY: usize = 40;
/// Cap on a cached body: the compact outputs never show it and a hit must stay cheap.
const BODY_MAX: usize = 20_000;
/// Cap on each kept comment's text.
const COMMENT_MAX_CHARS: usize = 2000;

fn issue_fields() -> String {
    format!(
        "number title state url closedAt updatedAt body author{{login}} repository{{nameWithOwner}} {LABELS} closedByPullRequestsReferences(first:10){{nodes{{number state}}}} comments(last:{COMMENTS_KEPT}){{totalCount nodes{{createdAt body author{{login}}}}}}"
    )
}

fn pr_fields() -> String {
    format!(
        "number title state url closedAt mergedAt updatedAt body isDraft headRefName baseRefName headRefOid mergeable mergeStateStatus reviewDecision author{{login}} repository{{nameWithOwner}} {LABELS} closingIssuesReferences(first:10){{nodes{{number}}}} reviewThreads(first:100){{nodes{{isResolved}}}} commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}"
    )
}

fn pr_fragment() -> String {
    format!("fragment P on PullRequest{{{}}}", pr_fields())
}

fn fragments() -> String {
    format!(
        "fragment I on Issue{{{}}} {}",
        issue_fields(),
        pr_fragment()
    )
}

/// One query for `numbers` of one repo: `i<n>: issueOrPullRequest(number:<n>)`.
#[must_use]
pub fn build_items_query(numbers: &[u64]) -> String {
    let aliases = numbers
        .iter()
        .map(|n| format!("i{n}:issueOrPullRequest(number:{n}){{{ANY}}}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "query($owner:String!,$name:String!){{{COST} repository(owner:$owner,name:$name){{{aliases}}}}} {}",
        fragments()
    )
}

/// A branch name safe to put inside a GraphQL string: `^[\w./+-]+$`.
#[must_use]
pub fn is_safe_branch(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'+' | b'-'))
}

/// PRs whose head is each branch of one repo: `h<i>: pullRequests(headRefName:"b")`.
///
/// # Errors
/// A branch name with characters a query cannot carry.
pub fn build_heads_query(
    heads: &[String],
    states: &[&str],
    per_head: usize,
) -> Result<String, String> {
    let st = if states.is_empty() {
        String::new()
    } else {
        format!(",states:[{}]", states.join(","))
    };
    let mut aliases = Vec::with_capacity(heads.len());
    for (i, h) in heads.iter().enumerate() {
        if !is_safe_branch(h) {
            return Err(format!(
                "branch name '{h}' has characters a query cannot carry"
            ));
        }
        aliases.push(format!(
            "h{i}:pullRequests(headRefName:\"{h}\",first:{per_head}{st},orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{...P}}}}"
        ));
    }
    Ok(format!(
        "query($owner:String!,$name:String!){{{COST} repository(owner:$owner,name:$name){{{}}}}} {}",
        aliases.join(" "),
        pr_fragment()
    ))
}

/// One search (`q` is a variable): issues and PRs of any repo it names.
#[must_use]
pub fn build_search_query(limit: usize) -> String {
    format!(
        "query($q:String!){{{COST} search(query:$q,type:ISSUE,first:{limit}){{issueCount nodes{{{ANY}}}}}}} {}",
        fragments()
    )
}

/// The search text for a PR list or item search: the repo, the kind and the user's words.
#[must_use]
pub fn search_text(
    repo: Option<&str>,
    kind: Option<ItemKind>,
    state: Option<&str>,
    text: Option<&str>,
) -> String {
    let parts = [
        repo.filter(|r| !r.is_empty()).map(|r| format!("repo:{r}")),
        kind.map(|k| format!("is:{}", k.word())),
        state
            .filter(|s| !s.is_empty() && *s != "all")
            .map(|s| format!("is:{s}")),
        text.filter(|t| !t.is_empty()).map(str::to_owned),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Items by number; `None` when GitHub has none.
pub(crate) type ItemsByNumber = Vec<(u64, Option<GhItem>)>;
/// PRs by branch, in the order asked.
pub(crate) type ItemsByHead = Vec<(String, Vec<GhItem>)>;

/// What a reply carries besides its value: the query's cost and the points left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed<T> {
    /// The parsed value.
    pub value: T,
    /// Points this query cost.
    pub cost: Option<u64>,
    /// Points left.
    pub remaining: Option<u64>,
    /// When they come back (RFC 3339).
    pub reset_at: Option<String>,
}

pub(crate) fn str_of<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

pub(crate) fn obj_of<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.get(key).filter(|x| x.is_object())
}

pub(crate) fn nodes_of(v: Option<&Value>) -> Vec<&Value> {
    v.and_then(|x| x.get("nodes"))
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().filter(|n| n.is_object()).collect())
}

/// The first `limit` UTF-16 units of `text` (JavaScript's `slice`), never splitting a character.
fn truncate_utf16(text: &str, limit: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in text.chars() {
        units += c.len_utf16();
        if units > limit {
            break;
        }
        out.push(c);
    }
    out
}

fn fill_pr(item: &mut GhItem, node: &Value) {
    let own = |k: &str| str_of(node, k).map(str::to_owned);

    item.is_draft = node.get("isDraft").and_then(Value::as_bool);
    item.head = own("headRefName");
    item.base = own("baseRefName");
    item.head_sha = own("headRefOid");
    item.mergeable = own("mergeable");
    item.merge_state_status = own("mergeStateStatus");
    item.review_decision = own("reviewDecision");
    let rollup = nodes_of(node.get("commits"))
        .first()
        .and_then(|c| obj_of(c, "commit"))
        .and_then(|c| obj_of(c, "statusCheckRollup"))
        .and_then(|r| str_of(r, "state"))
        .filter(|s| !s.is_empty());
    item.checks = Some(rollup.unwrap_or("NONE").to_owned());
    item.unresolved = Some(
        nodes_of(node.get("reviewThreads"))
            .iter()
            .filter(|t| t.get("isResolved").and_then(Value::as_bool) != Some(true))
            .count() as u64,
    );
    item.closes = Some(
        nodes_of(node.get("closingIssuesReferences"))
            .iter()
            .filter_map(|n| n.get("number").and_then(Value::as_u64))
            .collect(),
    );
}

fn fill_issue(item: &mut GhItem, node: &Value) {
    item.closed_by = Some(
        nodes_of(node.get("closedByPullRequestsReferences"))
            .iter()
            .filter_map(|n| {
                Some(ClosedBy {
                    number: n.get("number").and_then(Value::as_u64)?,
                    state: str_of(n, "state").unwrap_or_default().to_owned(),
                })
            })
            .collect(),
    );
    if let Some(comments) = obj_of(node, "comments") {
        item.comment_count = Some(
            comments
                .get("totalCount")
                .and_then(Value::as_u64)
                .unwrap_or(0),
        );
        item.comments = Some(
            nodes_of(Some(comments))
                .iter()
                .map(|c| ItemComment {
                    body: truncate_utf16(str_of(c, "body").unwrap_or_default(), COMMENT_MAX_CHARS),
                    author: obj_of(c, "author")
                        .and_then(|a| str_of(a, "login"))
                        .map(str::to_owned),
                    at: str_of(c, "createdAt").map(str::to_owned),
                })
                .collect(),
        );
    }
}

/// One reply node as an item. `repo` is the fallback when the node does not name its repository.
#[must_use]
pub fn map_item(node: &Value, repo: &str) -> Option<GhItem> {
    let number = node.get("number").and_then(Value::as_u64)?;
    let pr = str_of(node, "__typename") == Some("PullRequest") || node.get("headRefName").is_some();
    let slug = obj_of(node, "repository")
        .and_then(|r| str_of(r, "nameWithOwner"))
        .unwrap_or(repo);
    let own = |k: &str| str_of(node, k).map(str::to_owned);
    let mut item = GhItem {
        number,
        kind: if pr { ItemKind::Pr } else { ItemKind::Issue },
        repo: slug.to_owned(),
        title: own("title").unwrap_or_default(),
        state: own("state").unwrap_or_default(),
        url: own("url").unwrap_or_default(),
        labels: nodes_of(node.get("labels"))
            .iter()
            .filter_map(|l| str_of(l, "name").map(str::to_owned))
            .collect(),
        author: obj_of(node, "author")
            .and_then(|a| str_of(a, "login"))
            .map(str::to_owned),
        updated_at: own("updatedAt"),
        closed_at: own("closedAt"),
        merged_at: own("mergedAt"),
        body: str_of(node, "body").map(|b| truncate_utf16(b, BODY_MAX)),
        is_draft: None,
        head: None,
        base: None,
        head_sha: None,
        mergeable: None,
        merge_state_status: None,
        review_decision: None,
        checks: None,
        unresolved: None,
        closes: None,
        closed_by: None,
        comments: None,
        comment_count: None,
        complete: true,
    };
    if pr {
        fill_pr(&mut item, node);
    } else {
        fill_issue(&mut item, node);
    }
    Some(item)
}

fn first_message(errors: &[&Value]) -> Option<String> {
    errors
        .first()
        .and_then(|e| str_of(e, "message"))
        .map(str::to_owned)
}

struct Data<'a> {
    data: &'a Value,
    errors: Vec<&'a Value>,
}

fn data_of(root: &Value) -> Result<Data<'_>, String> {
    let errors: Vec<&Value> = root
        .get("errors")
        .and_then(Value::as_array)
        .map_or_default(|a| a.iter().filter(|e| e.is_object()).collect());
    match obj_of(root, "data") {
        Some(data) => Ok(Data { data, errors }),
        None => Err(first_message(&errors).unwrap_or_else(|| "GitHub reply had no data".into())),
    }
}

fn rate(data: &Value) -> (Option<u64>, Option<u64>, Option<String>) {
    let r = obj_of(data, "rateLimit");
    (
        r.and_then(|r| r.get("cost")).and_then(Value::as_u64),
        r.and_then(|r| r.get("remaining")).and_then(Value::as_u64),
        r.and_then(|r| str_of(r, "resetAt")).map(str::to_owned),
    )
}

/// `path[1]` as JavaScript's `String(path[1] ?? "")` would give it.
fn alias_of(error: &Value) -> Option<String> {
    let path = error.get("path")?.as_array()?;
    Some(match path.get(1) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    })
}

/// The repository node of a reply. An error other than `NOT_FOUND` on an alias fails the call, so a transient fault is never
/// cached as a missing item.
fn repo_node<'a>(
    root: &'a Value,
    is_alias: &dyn Fn(&str) -> bool,
) -> Result<(&'a Value, &'a Value), String> {
    let Data { data, errors } = data_of(root)?;
    let failed = errors.iter().find(|e| {
        str_of(e, "type") != Some("NOT_FOUND") && alias_of(e).is_none_or(|a| is_alias(&a))
    });
    if let Some(failed) = failed {
        return Err(str_of(failed, "message")
            .unwrap_or("GitHub error")
            .to_owned());
    }
    match obj_of(data, "repository") {
        Some(node) => Ok((node, data)),
        None => {
            Err(first_message(&errors).unwrap_or_else(|| "GitHub reply had no repository".into()))
        }
    }
}

fn is_indexed(prefix: char, alias: &str) -> bool {
    alias
        .strip_prefix(prefix)
        .is_some_and(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
}

pub(crate) fn finish<T>(value: T, data: &Value) -> Parsed<T> {
    let (cost, remaining, reset_at) = rate(data);
    Parsed {
        value,
        cost,
        remaining,
        reset_at,
    }
}

/// Each of `numbers` as an item, or `None` when GitHub has no such issue or PR.
///
/// # Errors
/// The text of the reply's error when it has no data, or a failure on an alias other than `NOT_FOUND`.
pub fn parse_items(
    reply: &Value,
    repo: &str,
    numbers: &[u64],
) -> Result<Parsed<ItemsByNumber>, String> {
    let (node, data) = repo_node(reply, &|a| is_indexed('i', a))?;
    let value = numbers
        .iter()
        .map(|n| {
            let item = node
                .get(format!("i{n}"))
                .filter(|v| v.is_object())
                .and_then(|raw| map_item(raw, repo));
            (*n, item)
        })
        .collect();
    Ok(finish(value, data))
}

/// The PRs of each branch, in the order `heads` was given. A repeated branch keeps its first position and last value.
///
/// # Errors
/// As `parse_items`.
pub fn parse_heads(
    reply: &Value,
    repo: &str,
    heads: &[String],
) -> Result<Parsed<ItemsByHead>, String> {
    let (node, data) = repo_node(reply, &|a| is_indexed('h', a))?;
    let mut value: Vec<(String, Vec<GhItem>)> = Vec::new();
    for (i, h) in heads.iter().enumerate() {
        let items: Vec<GhItem> = nodes_of(node.get(format!("h{i}")))
            .iter()
            .filter_map(|n| map_item(n, repo))
            .collect();
        match value.iter_mut().find(|(k, _)| k == h) {
            Some(slot) => slot.1 = items,
            None => value.push((h.clone(), items)),
        }
    }
    Ok(finish(value, data))
}

/// A search result: the total match count and the items shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    /// Matches GitHub counted.
    pub total: u64,
    /// The items returned.
    pub items: Vec<GhItem>,
}

/// A search reply.
///
/// # Errors
/// The text of the reply's error when it has no data.
pub fn parse_search(reply: &Value, fallback_repo: &str) -> Result<Parsed<SearchResult>, String> {
    let Data { data, .. } = data_of(reply)?;
    let search = obj_of(data, "search");
    let value = SearchResult {
        total: search
            .and_then(|s| s.get("issueCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        items: nodes_of(search)
            .iter()
            .filter_map(|n| map_item(n, fallback_repo))
            .collect(),
    };
    Ok(finish(value, data))
}

/// A map keyed like a JSON object, for callers that need the `Map` type.
#[must_use]
pub(crate) fn heads_object(heads: &[(String, Vec<GhItem>)]) -> Map<String, Value> {
    heads
        .iter()
        .map(|(k, items)| {
            (
                k.clone(),
                serde_json::to_value(items).unwrap_or(Value::Null),
            )
        })
        .collect()
}
