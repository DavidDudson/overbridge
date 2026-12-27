//! The rows of `overbridge prs refresh` and `reviews refresh`.
//!
//! A value JavaScript would print or order differently from `serde_json` is [`Bad::Unsupported`]:
//! the refresh writes nothing. A reply of the wrong shape is a failed read (`shape()`).

use ob_prlist::{JobState, Listed, is_rabbit_check, job_counts, merged_parent};
use serde_json::{Map, Value, json};

use crate::prlist_status::{
    Author, Bad, Check, Comment, Request, Review, Thread, View, ci_of_checks, count_threads,
    failing_checks, pending_checks, reviewer_statuses, sorted16,
};

mod review;

pub use review::rows_from_reviews;

type Obj = Map<String, Value>;

/// The largest integer a JavaScript number holds exactly.
const SAFE: i64 = 9_007_199_254_740_991;

/// The most PRs one search returns.
pub const MAX_PAGE_SIZE: usize = 100;

/// Extra PRs a full read asks for over the probe's count.
const PAGE_HEADROOM: usize = 5;

/// The most review requests one search returns.
pub const REVIEW_PAGE_SIZE: usize = 50;

/// How many recently merged PRs the list's last section reads.
const MERGED_PAGE_SIZE: usize = 10;

/// The fields read of each listed PR.
const PR_FRAGMENT: &str = "fragment F on PullRequest{url title isDraft updatedAt state headRefOid headRefName baseRefName isCrossRepository mergeable mergeStateStatus reviewDecision author{login}
labels(first:20){nodes{name} pageInfo{hasNextPage}}
reviewRequests(first:20){pageInfo{hasNextPage} nodes{requestedReviewer{__typename ...on User{login} ...on Bot{login} ...on Team{name}}}}
latestReviews(first:20){pageInfo{hasNextPage} nodes{author{__typename login} state submittedAt url}}
comments(last:100){pageInfo{hasPreviousPage} nodes{author{__typename login} body createdAt url}}
reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}
commits(last:1){nodes{commit{committedDate statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{__typename ...on CheckRun{name status conclusion detailsUrl startedAt completedAt} ...on StatusContext{context state targetUrl}}}}}}}}";

/// The search the probe runs.
const PROBE_QUERY: &str = "query($q:String!){search(query:$q,type:ISSUE,first:100){nodes{...on PullRequest{id url updatedAt mergeable commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

/// The fields read of each review request.
const REVIEW_FIELDS: &str = "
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
  reviewThreads(first: 100) { nodes { isResolved comments(first: 1) { nodes { author { __typename login } } } } }
  commits(last: 1) { nodes { commit { statusCheckRollup {
    state
    contexts(first: 50) { pageInfo { hasNextPage } nodes {
      __typename
      ... on CheckRun { name status conclusion detailsUrl }
      ... on StatusContext { context state targetUrl }
    } }
  } } } }
  body closingIssuesReferences(first: 10) { nodes { number repository { nameWithOwner } } }";

fn gh_graphql(args: Vec<String>) -> Vec<String> {
    ["gh", "api", "graphql"]
        .into_iter()
        .map(str::to_owned)
        .chain(args)
        .collect()
}

fn field(name: &str, value: &str) -> [String; 2] {
    ["-f".to_owned(), format!("{name}={value}")]
}

/// Your open PRs, narrowed to `orgs`.
#[must_use]
pub fn search_query(orgs: &[String]) -> String {
    let mut words = vec!["is:pr".to_owned(), "is:open".into(), "author:@me".into()];

    words.extend(orgs.iter().map(|obj| format!("user:{obj}")));
    words.push("sort:updated-desc".into());

    words.join(" ")
}

/// What you merged since the day before `now`.
fn merged_query(orgs: &[String], now: i64) -> Option<String> {
    let since = iso(now.saturating_sub(24 * 3_600_000))?;
    let mut words = vec![
        "is:pr".to_owned(),
        "is:merged".into(),
        "author:@me".into(),
        format!("merged:>={}", since.get(..10)?),
    ];

    words.extend(orgs.iter().map(|obj| format!("user:{obj}")));
    words.push("sort:updated-desc".into());

    Some(words.join(" "))
}

/// The search for up to `page_size` open PRs' ids, plus the recent merges.
#[must_use]
pub fn search_command(orgs: &[String], page_size: usize, now: i64) -> Option<Vec<String>> {
    let query = format!(
        "query($q:String!,$m:String!){{search(query:$q,type:ISSUE,first:{page_size}){{nodes{{...on PullRequest{{id}}}}}} recent:search(query:$m,type:ISSUE,first:{MERGED_PAGE_SIZE}){{nodes{{...on PullRequest{{number url title state updatedAt mergedAt author{{login}} repository{{nameWithOwner}}}}}}}}}}"
    );
    let mut args = Vec::new();

    args.extend(field("query", &query));
    args.extend(field("q", &search_query(orgs)));
    args.extend(field("m", &merged_query(orgs, now)?));

    Some(gh_graphql(args))
}

/// The details of the PRs with `ids`.
#[must_use]
pub fn detail_command(ids: &[String]) -> Vec<String> {
    let query = format!(
        "query($ids:[ID!]!){{nodes(ids:$ids){{...on PullRequest{{...F baseRef{{associatedPullRequests(first:1,orderBy:{{field:CREATED_AT,direction:DESC}}){{nodes{{number state baseRefName headRefOid}}}} target{{oid}} branchProtectionRule{{id}} rules{{totalCount}}}} number author{{login}} reviewDecision isInMergeQueue autoMergeRequest{{enabledAt}} repository{{nameWithOwner defaultBranchRef{{name}}}} commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}}}}}}} {PR_FRAGMENT}"
    );
    let mut args = Vec::new();

    args.extend(field("query", &query));

    for id in ids {
        args.extend(field("ids[]", id));
    }

    gh_graphql(args)
}

/// The probe's `gh` command.
#[must_use]
pub fn probe_command(quote: &str) -> Vec<String> {
    let mut args = Vec::new();

    args.extend(field("query", PROBE_QUERY));
    args.extend(field("q", quote));

    gh_graphql(args)
}

/// The details of the review requests with `ids`.
#[must_use]
pub fn review_detail_command(ids: &[String]) -> Vec<String> {
    let query =
        format!("query($ids:[ID!]!){{nodes(ids:$ids){{...on PullRequest{{{REVIEW_FIELDS} }}}}}}");
    let mut args = Vec::new();

    args.extend(field("query", &query));

    for id in ids {
        args.extend(field("ids[]", id));
    }

    gh_graphql(args)
}

/// Open PRs `login` is asked to review, in `org` when given.
pub fn review_search(login: &str, org: Option<&str>) -> String {
    format!(
        "is:pr is:open archived:false review-requested:{login}{} sort:updated-desc",
        org.map_or_else(String::new, |obj| format!(" org:{obj}"))
    )
}

#[must_use]
pub fn linked_command(query: &str) -> Vec<String> {
    gh_graphql(field("query", query).to_vec())
}

#[must_use]
pub fn linked_checks(node: &Value) -> (String, Vec<String>) {
    let Some(node) = node.as_object() else {
        return (ci_of_checks(None, &[]).to_owned(), Vec::new());
    };
    let checks: Vec<Check> = nodes(contexts(node)).into_iter().map(check_of).collect();
    let state = rollup_state(node);
    let ci = ci_of_checks(state.as_deref(), &checks).to_owned();
    let pending = if ci == "pending" && state.as_deref() == Some("PENDING") {
        pending_checks(&checks)
    } else {
        Vec::new()
    };
    (ci, pending)
}

/// The page size for a full read, from the probe's count.
#[must_use]
pub fn page_size_for(count: usize) -> usize {
    MAX_PAGE_SIZE.min(1.max(count.saturating_add(PAGE_HEADROOM)))
}

/// `new Date(ms).toISOString()`; none for a year JavaScript writes with a sign.
#[must_use]
pub fn iso(ms: i64) -> Option<String> {
    let days = ms.div_euclid(86_400_000);
    let rest = ms.rem_euclid(86_400_000);
    let zero = days.saturating_add(719_468);
    let era = zero.div_euclid(146_097);
    let doe = zero.rem_euclid(146_097);
    let yoe = doe
        .saturating_sub(doe / 1460)
        .saturating_add(doe / 36_524)
        .saturating_sub(doe / 146_096)
        / 365;
    let doy = doe.saturating_sub(
        yoe.saturating_mul(365)
            .saturating_add(yoe / 4)
            .saturating_sub(yoe / 100),
    );
    let mp = doy.saturating_mul(5).saturating_add(2) / 153;
    let day = doy
        .saturating_sub(mp.saturating_mul(153).saturating_add(2) / 5)
        .saturating_add(1);
    let month = if mp < 10 {
        mp.saturating_add(3)
    } else {
        mp.saturating_sub(9)
    };
    let year = yoe
        .saturating_add(era.saturating_mul(400))
        .saturating_add(i64::from(month <= 2));

    (0..=9999).contains(&year).then(|| {
        format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
            rest / 3_600_000,
            rest / 60_000 % 60,
            rest / 1000 % 60,
            rest % 1000
        )
    })
}

/// Parses a reply body.
///
/// # Errors
///
/// Returns [`Bad::Unsupported`] when JavaScript would read the body differently (a lone surrogate
/// escape, an out-of-range number or too deep nesting), and [`Bad::Error`] when it is not JSON.
pub fn parse_json(text: &str) -> Result<Value, Bad> {
    serde_json::from_str::<Value>(text).map_err(|err| {
        let why = err.to_string();

        // a lone surrogate escape, a number past a double and a very deep nesting are valid or invalid only to JavaScript
        if text.to_ascii_lowercase().contains("\\ud")
            || why.contains("recursion limit")
            || why.contains("out of range")
        {
            Bad::Unsupported
        } else {
            Bad::Error("GitHub reply was not JSON".to_owned())
        }
    })
}

fn object(val: Option<&Value>) -> Option<&Obj> {
    val.and_then(Value::as_object)
}

fn text<'a>(obj: &'a Obj, key: &str) -> Option<&'a str> {
    obj.get(key).and_then(Value::as_str)
}

fn owned(obj: &Obj, key: &str) -> Option<String> {
    text(obj, key).map(str::to_owned)
}

/// The string at key `byte` of the object under key `arg`.
fn nested(obj: &Obj, arg: &str, byte: &str) -> Option<String> {
    object(obj.get(arg)).and_then(|name_n| owned(name_n, byte))
}

/// The objects in a GraphQL connection's `nodes`.
fn nodes(connection: Option<&Value>) -> Vec<&Obj> {
    object(connection)
        .and_then(|ch| ch.get("nodes"))
        .and_then(Value::as_array)
        .map_or_else(Vec::new, |arg| {
            arg.iter().filter_map(Value::as_object).collect()
        })
}

/// The first error GitHub reported.
fn first_error(body: &Value) -> Option<String> {
    let first = object(Some(body))?.get("errors")?.as_array()?.first()?;

    owned(object(Some(first))?, "message")
}

/// A reply that is not the shape the reader expects.
pub(crate) fn shape() -> Bad {
    Bad::Error("unexpected reply shape".to_owned())
}

/// A JSON integer JavaScript prints as `serde_json` does.
fn exact(name_n: &serde_json::Number) -> Result<i64, Bad> {
    name_n
        .as_i64()
        .filter(|index| index.abs() <= SAFE)
        .ok_or(Bad::Unsupported)
}

fn strip_control(string: &str) -> String {
    string
        .chars()
        .filter(|ch| !matches!(*ch, '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{9f}'))
        .collect()
}

fn author_of(node: &Obj) -> Author {
    let author = object(node.get("author"));

    Author {
        login: author.and_then(|arg| owned(arg, "login")),
        kind: author.and_then(|arg| owned(arg, "__typename")),
    }
}

fn check_of(node: &Obj) -> Check {
    Check {
        name: owned(node, "name"),
        context: owned(node, "context"),
        status: owned(node, "status"),
        conclusion: owned(node, "conclusion"),
        state: owned(node, "state"),
        details_url: owned(node, "detailsUrl"),
        target_url: owned(node, "targetUrl"),
        started_at: owned(node, "startedAt"),
    }
}

/// The head commit's rollup state (the first node, object or not).
fn rollup_state(node: &Obj) -> Option<String> {
    let first = object(node.get("commits"))?
        .get("nodes")?
        .as_array()?
        .first()?;
    let rollup = object(object(Some(first))?.get("commit")?.get("statusCheckRollup"))?;

    owned(rollup, "state")
}

/// The first object node's commit.
fn head_commit(node: &Obj) -> Option<&Obj> {
    object(
        nodes(node.get("commits"))
            .first()
            .and_then(|name_n| name_n.get("commit")),
    )
}

/// The head commit's check contexts connection.
fn contexts(node: &Obj) -> Option<&Value> {
    head_commit(node)
        .and_then(|ch| object(ch.get("statusCheckRollup")))
        .and_then(|string| string.get("contexts"))
}

/// Whether the connection's page info says it was cut.
fn cut_short(connection: Option<&Value>, flag: &str) -> bool {
    object(connection)
        .and_then(|ch| object(ch.get("pageInfo")))
        .and_then(|index| index.get(flag))
        == Some(&Value::Bool(true))
}

/// The later of the head's commit time and its first check's start.
fn head_pushed_at(node: &Obj, checks: &[Check]) -> Option<String> {
    let committed = head_commit(node).and_then(|ch| owned(ch, "committedDate"));
    let started = sorted16(
        checks
            .iter()
            .filter_map(|ch| ch.started_at.clone().filter(|string| !string.is_empty()))
            .collect(),
        false,
    )
    .into_iter()
    .next();
    let times = [committed, started]
        .into_iter()
        .flatten()
        .filter(|item| !item.is_empty())
        .collect();

    sorted16(times, false).pop()
}

/// What a row reads of a detail node.
struct Mapped {
    view: View,
    merge_state: Option<String>,
    head: Option<String>,
    pushed_at: Option<String>,
    human: u64,
    bot: u64,
    requested: usize,
}

fn map_pr(node: &Obj) -> Mapped {
    let checks: Vec<Check> = nodes(contexts(node)).into_iter().map(check_of).collect();
    let requests: Vec<Request> = nodes(node.get("reviewRequests"))
        .into_iter()
        .filter_map(|result| object(result.get("requestedReviewer")))
        .map(|result| Request {
            login: owned(result, "login"),
            name: owned(result, "name"),
        })
        .collect();
    let threads: Vec<Thread> = nodes(node.get("reviewThreads"))
        .into_iter()
        .map(|item| {
            let first = nodes(item.get("comments")).first().map(|ch| author_of(ch));

            Thread {
                resolved: item.get("isResolved") == Some(&Value::Bool(true)),
                login: first
                    .as_ref()
                    .and_then(|arg| arg.login.clone())
                    .unwrap_or_default(),
                kind: first.and_then(|arg| arg.kind),
            }
        })
        .collect();
    let counts = count_threads(&threads);

    Mapped {
        pushed_at: head_pushed_at(node, &checks),
        requested: requests.len(),
        view: View {
            requests,
            reviews: nodes(node.get("latestReviews"))
                .into_iter()
                .map(|result| Review {
                    author: author_of(result),
                    state: owned(result, "state"),
                    submitted_at: owned(result, "submittedAt"),
                    url: owned(result, "url"),
                })
                .collect(),
            comments: nodes(node.get("comments"))
                .into_iter()
                .map(|ch| Comment {
                    author: author_of(ch),
                    body: owned(ch, "body"),
                    created_at: owned(ch, "createdAt"),
                    url: owned(ch, "url"),
                })
                .collect(),
            checks,
            copilot_threads: counts.copilot,
            rabbit_threads: counts.rabbit,
        },
        merge_state: owned(node, "mergeStateStatus"),
        head: owned(node, "headRefOid"),
        human: counts.human,
        bot: counts.bot,
    }
}

/// A canonical `YYYY-MM-DDTHH:MM:SSZ` time, which `localeCompare` orders as bytes do.
fn is_plain_time(string: &str) -> bool {
    let byte = string.as_bytes();

    byte.len() == 20
        && byte.iter().enumerate().all(|(index, ch)| match index {
            4 | 7 => *ch == b'-',
            10 => *ch == b'T',
            13 | 16 => *ch == b':',
            19 => *ch == b'Z',
            _ => ch.is_ascii_digit(),
        })
}

/// A key JavaScript lists before the others (an array index).
#[must_use]
pub fn is_index(key_k: &str) -> bool {
    !key_k.is_empty()
        && key_k.bytes().all(|byte| byte.is_ascii_digit())
        && (key_k == "0" || !key_k.starts_with('0'))
}

/// Each bot login's newest review or comment time, in the order JavaScript's `Object.fromEntries` lists them.
fn activity_of(view: &View) -> Result<Option<Obj>, Bad> {
    let mut events: Vec<(&str, &str)> = Vec::new();
    let reviews = view
        .reviews
        .iter()
        .map(|result| (&result.author, result.submitted_at.as_deref()));
    let comments = view
        .comments
        .iter()
        .filter(|ch| !is_rabbit_check(ch.author.login.as_deref().unwrap_or("")))
        .map(|ch| (&ch.author, ch.created_at.as_deref()));

    for (who, at) in reviews.chain(comments) {
        if let (Some("Bot"), Some(login), Some(at)) =
            (who.kind.as_deref(), who.login.as_deref(), at)
            && !login.is_empty()
            && !at.is_empty()
        {
            events.push((login, at));
        }
    }

    if events.len() > 1 && events.iter().any(|(_, at)| !is_plain_time(at)) {
        return Err(Bad::Unsupported);
    }

    if events.iter().any(|(login, _)| is_index(login)) {
        return Err(Bad::Unsupported);
    }
    events.sort_by(|arg, byte| arg.1.cmp(byte.1));
    let mut out = Obj::new();

    for (login, at) in events {
        out.insert(login.to_owned(), json!(at));
    }

    Ok((!out.is_empty()).then_some(out))
}

/// The identity fields both kinds of row of the list start with.
fn identity(node: &Obj, url: &str, number: i64) -> Obj {
    let mut row = Obj::new();

    row.insert(
        "repo".into(),
        json!(strip_control(
            &nested(node, "repository", "nameWithOwner").unwrap_or_default()
        )),
    );
    row.insert("number".into(), json!(number));
    row.insert(
        "title".into(),
        json!(strip_control(text(node, "title").unwrap_or(""))),
    );
    row.insert("url".into(), json!(url));
    row.insert(
        "author".into(),
        json!(strip_control(
            &nested(node, "author", "login").unwrap_or_default()
        )),
    );

    row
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

/// The merge state, failing and pending checks and thread counts of an open row.
fn insert_state_fields(row: &mut Obj, module: &Mapped, ci: &str, rollup: Option<&str>) {
    if let Some(string) = module
        .merge_state
        .as_deref()
        .filter(|string| !string.is_empty())
    {
        row.insert("mergeState".into(), json!(string));
    }
    let failing = failing_checks(&module.view.checks);

    if !failing.is_empty() {
        row.insert("failing".into(), json!(failing));
    }

    if ci == "pending" && rollup == Some("PENDING") {
        row.insert("pending".into(), json!(pending_checks(&module.view.checks)));
    }

    if let Some(jobs) = jobs_of(&module.view.checks) {
        row.insert("jobs".into(), jobs);
    }

    if module.human > 0 {
        row.insert("humanThreads".into(), json!(module.human));
    }

    if module.bot > 0 {
        row.insert("botThreads".into(), json!(module.bot));
    }
}

/// The branch names and the flags read off the node itself.
fn insert_ref_fields(row: &mut Obj, node: &Obj, module: &Mapped) {
    for (key, from) in [("branch", "headRefName"), ("base", "baseRefName")] {
        if let Some(val) = text(node, from).filter(|val| !val.is_empty()) {
            row.insert(key.into(), json!(val));
        }
    }

    if let Some(parent) = merged_parent(node) {
        row.insert("parentMerged".into(), json!(parent));
    }

    if node.get("isCrossRepository") == Some(&Value::Bool(true)) {
        row.insert("crossRepo".into(), json!(true));
    }

    if module.requested > 0 {
        row.insert("reviewRequested".into(), json!(true));
    }

    if node.get("isInMergeQueue") == Some(&Value::Bool(true)) {
        row.insert("queued".into(), json!(true));
    }

    if node.get("autoMergeRequest").is_some_and(Value::is_object) {
        row.insert("autoMerge".into(), json!(true));
    }

    if let Some(val) = text(node, "mergeable") {
        row.insert("mergeable".into(), json!(val));
    }
}

/// The head commit fields and whether the checks were cut short.
fn insert_head_fields(row: &mut Obj, node: &Obj, module: &Mapped) {
    if let Some(val) = module.head.as_deref().filter(|val| !val.is_empty()) {
        row.insert("head".into(), json!(val));
    }

    if let Some(val) = module.pushed_at.as_deref().filter(|val| !val.is_empty()) {
        row.insert("headPushedAt".into(), json!(val));
    }

    if cut_short(contexts(node), "hasNextPage") {
        row.insert("checksCut".into(), json!(true));
    }
}

/// One detail node as a row; none for a node with no URL or number.
fn open_row(node: &Obj) -> Result<Option<Value>, Bad> {
    let Some(url) = text(node, "url") else {
        return Ok(None);
    };
    let Some(number) = node.get("number").and_then(Value::as_number) else {
        return Ok(None);
    };
    let module = map_pr(node);
    let state = rollup_state(node);
    let mut row = identity(node, url, exact(number)?);

    row.insert(
        "draft".into(),
        json!(node.get("isDraft") == Some(&Value::Bool(true))),
    );
    row.insert(
        "updatedAt".into(),
        json!(text(node, "updatedAt").unwrap_or("")),
    );
    let ci = ci_of_checks(state.as_deref(), &module.view.checks);
    row.insert("ci".into(), json!(ci));
    row.insert(
        "decision".into(),
        json!(text(node, "reviewDecision").unwrap_or("")),
    );
    row.insert(
        "bots".into(),
        Value::Array(reviewer_statuses(&module.view, url)?),
    );

    insert_state_fields(&mut row, &module, ci, state.as_deref());
    insert_ref_fields(&mut row, node, &module);
    insert_head_fields(&mut row, node, &module);

    if let Some(arg) = activity_of(&module.view)? {
        row.insert("activity".into(), Value::Object(arg));
    }

    Ok(Some(Value::Object(row)))
}

/// A recently merged PR as a row.
fn merged_row(node: &Obj) -> Result<Option<Value>, Bad> {
    let (Some(url), Some(number)) = (
        text(node, "url"),
        node.get("number").and_then(Value::as_number),
    ) else {
        return Ok(None);
    };

    if text(node, "state") != Some("MERGED") {
        return Ok(None);
    }
    let mut row = identity(node, url, exact(number)?);

    row.insert("draft".into(), json!(false));
    row.insert(
        "updatedAt".into(),
        json!(
            text(node, "mergedAt")
                .or_else(|| text(node, "updatedAt"))
                .unwrap_or("")
        ),
    );
    row.insert("merged".into(), json!(true));

    Ok(Some(Value::Object(row)))
}

/// What the search reads: the open PRs' ids in search order, and the recent merges as rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Search {
    pub ids: Vec<String>,
    pub merged: Vec<Value>,
}

/// The search reply's ids and merged rows.
///
/// # Errors
///
/// Returns [`Bad::Error`] when the reply has no search results (with GitHub's first error message
/// if it gave one), and propagates the failure of [`parse_json`] or of reading a merged row.
pub fn search_from_graphql(out: &str) -> Result<Search, Bad> {
    let body = parse_json(out)?;
    let data = object(object(Some(&body)).and_then(|byte| byte.get("data")));
    let list = data
        .and_then(|dir| object(dir.get("search")))
        .and_then(|string| string.get("nodes"))
        .and_then(Value::as_array);
    let Some(list) = list else {
        return Err(Bad::Error(first_error(&body).unwrap_or_else(|| {
            "GitHub reply had no search results".to_owned()
        })));
    };
    let ids = list
        .iter()
        .filter_map(|name_n| object(Some(name_n)).and_then(|name_n| owned(name_n, "id")))
        .collect();
    let mut merged = Vec::new();

    if let Some(recent) = data
        .and_then(|dir| object(dir.get("recent")))
        .and_then(|result| result.get("nodes"))
        .and_then(Value::as_array)
    {
        for name_n in recent.iter().filter_map(Value::as_object) {
            merged.extend(merged_row(name_n)?);
        }
    }

    Ok(Search { ids, merged })
}

/// The rows of a detail reply.
///
/// # Errors
///
/// Returns [`Bad::Error`] when the reply has no pull requests (with GitHub's first error message if
/// it gave one), and propagates the failure of [`parse_json`] or of reading a row.
pub fn rows_from_details(out: &str) -> Result<Vec<Value>, Bad> {
    let body = parse_json(out)?;
    let list = object(object(Some(&body)).and_then(|byte| byte.get("data")))
        .and_then(|dir| dir.get("nodes"))
        .and_then(Value::as_array);
    let Some(list) = list else {
        return Err(Bad::Error(
            first_error(&body).unwrap_or_else(|| "GitHub reply had no PRs".to_owned()),
        ));
    };
    let mut rows = Vec::new();

    for name_n in list.iter().filter_map(Value::as_object) {
        rows.extend(open_row(name_n)?);
    }

    Ok(rows)
}

/// What a probe saw: the search's signature and how many PRs it found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    pub signature: String,
    pub count: usize,
    /// The PRs found, in search order.
    pub found: Vec<Listed>,
}

/// The head commit's rollup as the probe reads it.
fn probe_rollup(node: &Obj) -> Option<String> {
    let last = object(node.get("commits"))?
        .get("nodes")?
        .as_array()?
        .first()?;
    let state = object(object(Some(last))?.get("commit")?.get("statusCheckRollup"))?;

    owned(state, "state")
}

/// The signature and count of a probe reply.
///
/// # Errors
///
/// Returns [`Bad::Error`] when the reply has no search results (with GitHub's first error message
/// if it gave one), and propagates the failure of [`parse_json`].
pub fn parse_probe(out: &str) -> Result<Probe, Bad> {
    let body = parse_json(out)?;
    let list = object(object(Some(&body)).and_then(|byte| byte.get("data")))
        .and_then(|dir| object(dir.get("search")))
        .and_then(|string| string.get("nodes"))
        .and_then(Value::as_array);
    let Some(list) = list else {
        return Err(Bad::Error(first_error(&body).unwrap_or_else(|| {
            "GitHub reply had no search results".to_owned()
        })));
    };
    let found: Vec<Listed> = list
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|name_n| {
            let url = text(name_n, "url")?;
            let state = probe_rollup(name_n).unwrap_or_default();
            // a base that moves turns a PR conflicting with no new update time
            let mergeable = text(name_n, "mergeable").unwrap_or("");

            Some(Listed {
                id: owned(name_n, "id").unwrap_or_default(),
                url: url.to_owned(),
                line: format!(
                    "{url} {} {state} {mergeable}",
                    text(name_n, "updatedAt").unwrap_or("")
                ),
            })
        })
        .collect();
    let lines = found.iter().map(|pull| pull.line.clone()).collect();

    Ok(Probe {
        signature: sorted16(lines, false).join("\n"),
        count: found.len(),
        found,
    })
}

/// A row's `updatedAt` in seconds, from a plain `YYYY-MM-DDTHH:MM:SSZ` time; any other shape is unsupported.
fn seconds(row: &Value) -> Result<i64, Bad> {
    let text = row
        .get("updatedAt")
        .and_then(Value::as_str)
        .ok_or(Bad::Unsupported)?;

    if !is_plain_time(text) {
        return Err(Bad::Unsupported);
    }
    let num = |from: usize, to: usize| -> Result<i64, Bad> {
        text.get(from..to)
            .and_then(|digits| digits.parse::<i64>().ok())
            .ok_or(Bad::Unsupported)
    };
    let (year, month, day) = (num(0, 4)?, num(5, 7)?, num(8, 10)?);
    let (hour, minute, sec) = (num(11, 13)?, num(14, 16)?, num(17, 19)?);
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let last = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => 0,
    };

    if day < 1 || day > last || hour > 23 || minute > 59 || sec > 59 {
        return Err(Bad::Unsupported);
    }
    let year = if month <= 2 {
        year.saturating_sub(1)
    } else {
        year
    };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = ((month.saturating_add(9) % 12)
        .saturating_mul(153)
        .saturating_add(2)
        / 5)
    .saturating_add(day)
    .saturating_sub(1);
    let doe = yoe
        .saturating_mul(365)
        .saturating_add(yoe / 4)
        .saturating_sub(yoe / 100)
        .saturating_add(doy);
    let days = era
        .saturating_mul(146_097)
        .saturating_add(doe)
        .saturating_sub(719_468);

    Ok(days
        .saturating_mul(86_400)
        .saturating_add(hour.saturating_mul(3600))
        .saturating_add(minute.saturating_mul(60))
        .saturating_add(sec))
}

/// Rows deduplicated by URL (the first place, the last row), newest update first.
///
/// # Errors
///
/// Returns [`Bad`] when a row's update time cannot be read.
pub fn merge_rows(lists: Vec<Vec<Value>>) -> Result<Vec<Value>, Bad> {
    let mut rows: Vec<Value> = Vec::new();

    for row in lists.into_iter().flatten() {
        let url = row.get("url").and_then(Value::as_str).unwrap_or("");

        match rows
            .iter_mut()
            .find(|result| result.get("url").and_then(Value::as_str) == Some(url))
        {
            Some(slot) => *slot = row,
            None => rows.push(row),
        }
    }
    let mut keyed = rows
        .into_iter()
        .map(|result| seconds(&result).map(|string| (string, result)))
        .collect::<Result<Vec<_>, _>>()?;

    keyed.sort_by_key(|key_k| std::cmp::Reverse(key_k.0));

    Ok(keyed.into_iter().map(|(_, result)| result).collect())
}

/// Only rows in `orgs`; no orgs means every owner.
///
/// # Errors
///
/// Returns [`Bad::Unsupported`] when a row's repo name is not ASCII, since JavaScript lower-cases it differently.
pub fn filter_orgs(rows: Vec<Value>, orgs: &[String]) -> Result<Vec<Value>, Bad> {
    if orgs.is_empty() {
        return Ok(rows);
    }
    let mut kept = Vec::new();

    for row in rows {
        let repo = row.get("repo").and_then(Value::as_str).unwrap_or("");

        if !repo.is_ascii() {
            return Err(Bad::Unsupported);
        }
        let repo = repo.to_ascii_lowercase();

        if orgs
            .iter()
            .any(|obj| repo.starts_with(&format!("{}/", obj.to_ascii_lowercase())))
        {
            kept.push(row);
        }
    }

    Ok(kept)
}
