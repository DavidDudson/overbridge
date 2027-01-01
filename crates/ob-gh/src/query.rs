//! The GraphQL documents of the bulk read and the parsers of their replies.

use serde_json::{Map, Value};

use crate::item::COMMENTS_KEPT;
use ob_forge::{ClosedBy, ForgeItem, ItemComment, ItemKind, ItemRef};

const LABELS: &str = "labels(first:20){nodes{name}}";
const COST: &str = "rateLimit{cost remaining resetAt}";
const ANY: &str = "__typename ...I ...P";
/// What is read of a parent, sub-issue or blocker.
const REF: &str = "number title state repository{nameWithOwner}";

/// Items per query: every one asks for a few small connections, so a larger set is paged.
pub(crate) const ITEMS_PER_QUERY: usize = 40;
/// Cap on a cached body: the compact outputs never show it and a hit must stay cheap.
const BODY_MAX: usize = 20_000;
/// Cap on each kept comment's text.
const COMMENT_MAX_CHARS: usize = 8000;

fn issue_fields() -> String {
    format!(
        "number title state url closedAt updatedAt body author{{login}} repository{{nameWithOwner}} {LABELS} assignees(first:10){{nodes{{login}}}} milestone{{title}} closedByPullRequestsReferences(first:10){{nodes{{number state}}}} parent{{{REF}}} subIssues(first:100){{nodes{{{REF}}}}} blockedBy(first:50){{nodes{{{REF}}}}} comments(last:{COMMENTS_KEPT}){{totalCount nodes{{createdAt body author{{login}}}}}}"
    )
}

fn pr_fields() -> String {
    format!(
        "number title state url closedAt mergedAt updatedAt body isDraft headRefName baseRefName headRefOid mergeable mergeStateStatus reviewDecision author{{login}} repository{{nameWithOwner}} {LABELS} closingIssuesReferences(first:10){{nodes{{number}}}} reviewThreads(first:100){{pageInfo{{hasNextPage}} nodes{{isResolved comments{{totalCount}}}}}} commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}"
    )
}

fn pr_fragment(extra: &str) -> String {
    format!("fragment P on PullRequest{{{}{extra}}}", pr_fields())
}

fn fragments(pr_extra: &str) -> String {
    format!(
        "fragment I on Issue{{{}}} {}",
        issue_fields(),
        pr_fragment(pr_extra)
    )
}

/// One query for `numbers` of one repo: `i<n>: issueOrPullRequest(number:<n>)`.
#[must_use]
pub fn build_items_query(numbers: &[u64]) -> String {
    let aliases = numbers
        .iter()
        .map(|number| format!("i{number}:issueOrPullRequest(number:{number}){{{ANY}}}"))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "query($owner:String!,$name:String!){{{COST} repository(owner:$owner,name:$name){{{aliases}}}}} {}",
        fragments(&format!(
            " comments(last:{COMMENTS_KEPT}){{totalCount nodes{{createdAt body author{{login}}}}}}"
        ))
    )
}

/// A branch name safe to put inside a GraphQL string: `^[\w./+-]+$`.
#[must_use]
pub(crate) fn is_safe_branch(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b'+' | b'-')
        })
}

/// PRs whose head is each branch of one repo: `h<i>: pullRequests(headRefName:"b")`.
///
/// # Errors
/// A branch name with characters a query cannot carry.
pub(crate) fn build_heads_query(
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
    for (index, head) in heads.iter().enumerate() {
        if !is_safe_branch(head) {
            return Err(format!(
                "branch name '{head}' has characters a query cannot carry"
            ));
        }
        aliases.push(format!(
            "h{index}:pullRequests(headRefName:\"{head}\",first:{per_head}{st},orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{...P}}}}"
        ));
    }
    Ok(format!(
        "query($owner:String!,$name:String!){{{COST} repository(owner:$owner,name:$name){{{}}}}} {}",
        aliases.join(" "),
        pr_fragment("")
    ))
}

/// One search (`q` is a variable): issues and PRs of any repo it names.
#[must_use]
pub(crate) fn build_search_query(limit: usize) -> String {
    format!(
        "query($q:String!){{{COST} search(query:$q,type:ISSUE,first:{limit}){{issueCount nodes{{{ANY}}}}}}} {}",
        fragments("")
    )
}

/// The search text for a PR list or item search: the repo, the kind and the user's words.
#[must_use]
pub(crate) fn search_text(
    repo: Option<&str>,
    kind: Option<ItemKind>,
    state: Option<&str>,
    text: Option<&str>,
) -> String {
    let parts = [
        repo.filter(|repo_name| !repo_name.is_empty())
            .map(|repo_name| format!("repo:{repo_name}")),
        kind.map(|key| format!("is:{}", key.word())),
        state
            .filter(|text| !text.is_empty() && *text != "all")
            .map(|text| format!("is:{text}")),
        text.filter(|text| !text.is_empty()).map(str::to_owned),
    ];
    parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// Items by number; `None` when GitHub has none.
pub(crate) type ItemsByNumber = Vec<(u64, Option<ForgeItem>)>;
/// PRs by branch, in the order asked.
pub(crate) type ItemsByHead = Vec<(String, Vec<ForgeItem>)>;

/// What a reply carries besides its value: the query's cost and the points left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed<Payload> {
    /// The parsed value.
    pub value: Payload,
    /// Points this query cost.
    pub cost: Option<u64>,
    /// Points left.
    pub remaining: Option<u64>,
    /// When they come back (RFC 3339).
    pub reset_at: Option<String>,
}

pub(crate) fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

pub(crate) fn obj_of<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    value.get(key).filter(|node| node.is_object())
}

pub(crate) fn nodes_of(value: Option<&Value>) -> Vec<&Value> {
    value
        .and_then(|container| container.get("nodes"))
        .and_then(Value::as_array)
        .map_or_default(|array| array.iter().filter(|node| node.is_object()).collect())
}

/// The first `limit` UTF-16 units of `text`, never splitting a character.
fn truncate_utf16(text: &str, limit: usize) -> String {
    let mut units = 0_usize;
    let mut out = String::new();
    for ch in text.chars() {
        units = units.saturating_add(ch.len_utf16());
        if units > limit {
            break;
        }
        out.push(ch);
    }
    out
}

fn fill_pr(item: &mut ForgeItem, node: &Value) {
    let own = |key: &str| str_of(node, key).map(str::to_owned);

    item.is_draft = node.get("isDraft").and_then(Value::as_bool);
    item.head = own("headRefName");
    item.base = own("baseRefName");
    item.head_sha = own("headRefOid");
    item.mergeable = own("mergeable");
    item.merge_state_status = own("mergeStateStatus");
    item.review_decision = own("reviewDecision");
    let rollup = nodes_of(node.get("commits"))
        .first()
        .and_then(|node| obj_of(node, "commit"))
        .and_then(|node| obj_of(node, "statusCheckRollup"))
        .and_then(|node| str_of(node, "state"))
        .filter(|text| !text.is_empty());
    item.checks = Some(rollup.unwrap_or("NONE").to_owned());
    item.unresolved = Some(
        nodes_of(node.get("reviewThreads"))
            .iter()
            .filter(|text| text.get("isResolved").and_then(Value::as_bool) != Some(true))
            .count()
            .try_into()
            .unwrap_or(u64::MAX),
    );
    item.review_comments = review_comments(node);
    item.closes = Some(
        nodes_of(node.get("closingIssuesReferences"))
            .iter()
            .filter_map(|node| node.get("number").and_then(Value::as_u64))
            .collect(),
    );
}

fn review_comments(node: &Value) -> Option<u64> {
    let threads = obj_of(node, "reviewThreads")?;
    if threads.pointer("/pageInfo/hasNextPage") != Some(&Value::Bool(false)) {
        return None;
    }
    nodes_of(Some(threads))
        .iter()
        .try_fold(0_u64, |sum, thread| {
            let count = thread.pointer("/comments/totalCount")?.as_u64()?;
            Some(sum.saturating_add(count))
        })
}

fn item_ref(node: &Value, repo: &str) -> Option<ItemRef> {
    Some(ItemRef {
        number: node.get("number").and_then(Value::as_u64)?,
        repo: obj_of(node, "repository")
            .and_then(|node| str_of(node, "nameWithOwner"))
            .unwrap_or(repo)
            .to_owned(),
        state: str_of(node, "state").unwrap_or_default().to_owned(),
        title: str_of(node, "title").unwrap_or_default().to_owned(),
    })
}

/// The connection `key` as refs; none when the reply did not carry it.
fn item_refs(node: &Value, key: &str, repo: &str) -> Option<Vec<ItemRef>> {
    let held = obj_of(node, key)?;
    Some(
        nodes_of(Some(held))
            .into_iter()
            .filter_map(|node| item_ref(node, repo))
            .collect(),
    )
}

fn fill_issue(item: &mut ForgeItem, node: &Value) {
    item.parent = obj_of(node, "parent").and_then(|node| item_ref(node, &item.repo));
    item.sub_issues = item_refs(node, "subIssues", &item.repo);
    item.blocked_by = item_refs(node, "blockedBy", &item.repo);
    item.closed_by = Some(
        nodes_of(node.get("closedByPullRequestsReferences"))
            .iter()
            .filter_map(|node| {
                Some(ClosedBy {
                    number: node.get("number").and_then(Value::as_u64)?,
                    state: str_of(node, "state").unwrap_or_default().to_owned(),
                })
            })
            .collect(),
    );
    let assignees: Vec<String> = nodes_of(node.get("assignees"))
        .iter()
        .filter_map(|who| str_of(who, "login").map(str::to_owned))
        .collect();
    item.assignees = (!assignees.is_empty()).then_some(assignees);
    item.milestone = obj_of(node, "milestone")
        .and_then(|milestone| str_of(milestone, "title"))
        .map(str::to_owned);
}

fn fill_comments(item: &mut ForgeItem, node: &Value) {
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
                .map(|comment| ItemComment {
                    body: truncate_utf16(
                        str_of(comment, "body").unwrap_or_default(),
                        COMMENT_MAX_CHARS,
                    ),
                    author: obj_of(comment, "author")
                        .and_then(|author| str_of(author, "login"))
                        .map(str::to_owned),
                    at: str_of(comment, "createdAt").map(str::to_owned),
                })
                .collect(),
        );
    }
}

/// One reply node as an item. `repo` is the fallback when the node does not name its repository.
#[must_use]
pub fn map_item(node: &Value, repo: &str) -> Option<ForgeItem> {
    let number = node.get("number").and_then(Value::as_u64)?;
    let pr = str_of(node, "__typename") == Some("PullRequest") || node.get("headRefName").is_some();
    let slug = obj_of(node, "repository")
        .and_then(|node| str_of(node, "nameWithOwner"))
        .unwrap_or(repo);
    let own = |key: &str| str_of(node, key).map(str::to_owned);
    let mut item = ForgeItem {
        number,
        kind: if pr { ItemKind::Pr } else { ItemKind::Issue },
        repo: slug.to_owned(),
        title: own("title").unwrap_or_default(),
        state: own("state").unwrap_or_default(),
        url: own("url").unwrap_or_default(),
        labels: nodes_of(node.get("labels"))
            .iter()
            .filter_map(|label| str_of(label, "name").map(str::to_owned))
            .collect(),
        author: obj_of(node, "author")
            .and_then(|author| str_of(author, "login"))
            .map(str::to_owned),
        updated_at: own("updatedAt"),
        closed_at: own("closedAt"),
        merged_at: own("mergedAt"),
        body: str_of(node, "body").map(|body| truncate_utf16(body, BODY_MAX)),
        is_draft: None,
        head: None,
        base: None,
        head_sha: None,
        mergeable: None,
        merge_state_status: None,
        review_decision: None,
        checks: None,
        unresolved: None,
        review_comments: None,
        closes: None,
        closed_by: None,
        parent: None,
        sub_issues: None,
        blocked_by: None,
        comments: None,
        comment_count: None,
        assignees: None,
        milestone: None,
        complete: true,
    };
    fill_comments(&mut item, node);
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
        .and_then(|error| str_of(error, "message"))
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
        .map_or_default(|array| array.iter().filter(|error| error.is_object()).collect());
    match obj_of(root, "data") {
        Some(data) => Ok(Data { data, errors }),
        None => Err(first_message(&errors).unwrap_or_else(|| "GitHub reply had no data".into())),
    }
}

fn rate(data: &Value) -> (Option<u64>, Option<u64>, Option<String>) {
    let rate_limit = obj_of(data, "rateLimit");
    (
        rate_limit
            .and_then(|node| node.get("cost"))
            .and_then(Value::as_u64),
        rate_limit
            .and_then(|node| node.get("remaining"))
            .and_then(Value::as_u64),
        rate_limit
            .and_then(|node| str_of(node, "resetAt"))
            .map(str::to_owned),
    )
}

/// `path[1]` as text, empty when it is missing or null.
fn alias_of(error: &Value) -> Option<String> {
    let path = error.get("path")?.as_array()?;
    Some(match path.get(1) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Null) | None => String::new(),
        Some(other) => other.to_string(),
    })
}

/// The repo node of a reply. A non-`NOT_FOUND` error on an alias fails the call, so a transient fault is
/// never cached as a missing item.
pub(crate) fn repo_node<'a>(
    root: &'a Value,
    is_alias: &dyn Fn(&str) -> bool,
) -> Result<(&'a Value, &'a Value), String> {
    let Data { data, errors } = data_of(root)?;
    let failed = errors.iter().find(|error| {
        str_of(error, "type") != Some("NOT_FOUND")
            && alias_of(error).is_none_or(|alias| is_alias(&alias))
    });
    if let Some(failed) = failed {
        return Err(str_of(failed, "message")
            .unwrap_or("GitHub error")
            .to_owned());
    }
    let node = obj_of(data, "repository").ok_or_else(|| {
        first_message(&errors).unwrap_or_else(|| "GitHub reply had no repository".into())
    })?;

    Ok((node, data))
}

fn is_indexed(prefix: char, alias: &str) -> bool {
    alias.strip_prefix(prefix).is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    })
}

pub(crate) fn finish<Payload>(value: Payload, data: &Value) -> Parsed<Payload> {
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
    let (node, data) = repo_node(reply, &|alias| is_indexed('i', alias))?;
    let value = numbers
        .iter()
        .map(|number| {
            let item = node
                .get(format!("i{number}"))
                .filter(|value| value.is_object())
                .and_then(|raw| map_item(raw, repo));
            (*number, item)
        })
        .collect();
    Ok(finish(value, data))
}

/// The PRs of each branch, in `heads` order; a repeated branch keeps its first position and last value.
///
/// # Errors
/// As `parse_items`.
pub fn parse_heads(
    reply: &Value,
    repo: &str,
    heads: &[String],
) -> Result<Parsed<ItemsByHead>, String> {
    let (node, data) = repo_node(reply, &|alias| is_indexed('h', alias))?;
    let mut value: Vec<(String, Vec<ForgeItem>)> = Vec::new();
    for (index, head) in heads.iter().enumerate() {
        let items: Vec<ForgeItem> = nodes_of(node.get(format!("h{index}")))
            .iter()
            .filter_map(|node| map_item(node, repo))
            .collect();
        match value.iter_mut().find(|(key, _)| key == head) {
            Some(slot) => slot.1 = items,
            None => value.push((head.clone(), items)),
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
    pub items: Vec<ForgeItem>,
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
            .and_then(|text| text.get("issueCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        items: nodes_of(search)
            .iter()
            .filter_map(|node| map_item(node, fallback_repo))
            .collect(),
    };
    Ok(finish(value, data))
}

/// A map keyed like a JSON object, for callers that need the `Map` type.
#[must_use]
pub(crate) fn heads_object(heads: &[(String, Vec<ForgeItem>)]) -> Map<String, Value> {
    heads
        .iter()
        .map(|(key, items)| {
            (
                key.clone(),
                serde_json::to_value(items).unwrap_or(Value::Null),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::map_item;

    #[rstest]
    #[case::summed(false, &[3, 2], Some(5))]
    #[case::no_threads(false, &[], Some(0))]
    #[case::cut_short(true, &[3], None)]
    fn review_comments_are_summed_over_every_thread(
        #[case] more: bool,
        #[case] counts: &[u64],
        #[case] want: Option<u64>,
    ) {
        let threads: Vec<Value> = counts
            .iter()
            .map(|count| json!({ "isResolved": false, "comments": { "totalCount": count } }))
            .collect();
        let node = json!({
            "number": 7,
            "headRefName": "b",
            "reviewThreads": { "pageInfo": { "hasNextPage": more }, "nodes": threads },
        });

        assert_eq!(
            map_item(&node, "o/r").and_then(|item| item.review_comments),
            want
        );
    }
}
