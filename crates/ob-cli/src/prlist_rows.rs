//! The rows of `overbridge prs refresh` and `reviews refresh`: the twins of `src/prs-refresh.ts`, `src/pr-batch.ts` (`mapPr`),
//! `src/review-batch.ts` and `src/prlist-probe.ts`.
//!
//! A reply shape TypeScript would trip over, or a value JavaScript would print differently from `serde_json`, is
//! [`Bad::Unsupported`]: the refresh is left to TypeScript before it writes anything.

use serde_json::{Map, Value, json};

use crate::prlist_status::{
    Author, Bad, Check, Comment, Request, Review, Thread, View, count_threads, failing_checks,
    pending_checks, reviewer_statuses, sorted16,
};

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

/// `PR_FRAGMENT` in `src/pr-batch.ts`.
const PR_FRAGMENT: &str = "fragment F on PullRequest{url title isDraft updatedAt state headRefOid headRefName baseRefName isCrossRepository mergeable mergeStateStatus reviewDecision author{login}
labels(first:20){nodes{name} pageInfo{hasNextPage}}
reviewRequests(first:20){pageInfo{hasNextPage} nodes{requestedReviewer{__typename ...on User{login} ...on Bot{login} ...on Team{name}}}}
latestReviews(first:20){pageInfo{hasNextPage} nodes{author{__typename login} state submittedAt url}}
comments(last:100){pageInfo{hasPreviousPage} nodes{author{__typename login} body createdAt url}}
reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}
commits(last:1){nodes{commit{committedDate statusCheckRollup{contexts(first:100){pageInfo{hasNextPage} nodes{__typename ...on CheckRun{name status conclusion detailsUrl startedAt completedAt} ...on StatusContext{context state targetUrl}}}}}}}}";

/// `PROBE_QUERY` in `src/prlist-probe.ts`.
const PROBE_QUERY: &str = "query($q:String!){search(query:$q,type:ISSUE,first:100){nodes{...on PullRequest{url updatedAt commits(last:1){nodes{commit{statusCheckRollup{state}}}}}}}}";

/// `PR_FIELDS` in `src/review-batch.ts`.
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
  reviewThreads(first: 100) { nodes { isResolved comments(first: 1) { nodes { author { login } } } } }
  commits(last: 1) { nodes { commit { statusCheckRollup {
    state
    contexts(first: 50) { pageInfo { hasNextPage } nodes {
      __typename
      ... on CheckRun { name status conclusion detailsUrl }
      ... on StatusContext { context state targetUrl }
    } }
  } } } }";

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

/// `searchQuery`: your open PRs, narrowed to `orgs`.
pub fn search_query(orgs: &[String]) -> String {
    let mut words = vec!["is:pr".to_owned(), "is:open".into(), "author:@me".into()];

    words.extend(orgs.iter().map(|obj| format!("user:{obj}")));
    words.push("sort:updated-desc".into());

    words.join(" ")
}

/// `mergedQuery`: what I merged since the day before `now`.
fn merged_query(orgs: &[String], now: i64) -> Option<String> {
    let since = iso(now - 24 * 3_600_000)?;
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

/// `graphqlCommand`: the search for up to `page_size` open PRs' ids, plus the recent merges.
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

/// `detailCommand`: the details of the PRs with `ids`.
pub fn detail_command(ids: &[String]) -> Vec<String> {
    let query = format!(
        "query($ids:[ID!]!){{nodes(ids:$ids){{...on PullRequest{{...F number author{{login}} reviewDecision isInMergeQueue autoMergeRequest{{enabledAt}} repository{{nameWithOwner}} commits(last:1){{nodes{{commit{{statusCheckRollup{{state}}}}}}}}}}}}}} {PR_FRAGMENT}"
    );
    let mut args = Vec::new();

    args.extend(field("query", &query));

    for id in ids {
        args.extend(field("ids[]", id));
    }

    gh_graphql(args)
}

/// `probeCommand`.
pub fn probe_command(quote: &str) -> Vec<String> {
    let mut args = Vec::new();

    args.extend(field("query", PROBE_QUERY));
    args.extend(field("q", quote));

    gh_graphql(args)
}

/// `reviewCommand`: one search of up to `page_size` review requests.
pub fn review_command(login: &str, org: Option<&str>, page_size: usize) -> Vec<String> {
    let query = format!(
        "query($q: String!) {{ search(query: $q, type: ISSUE, first: {page_size}) {{ nodes {{ ... on PullRequest {{{REVIEW_FIELDS} }} }} }} }}"
    );
    let mut args = Vec::new();

    args.extend(field("query", &query));
    args.extend(field("q", &review_search(login, org)));

    gh_graphql(args)
}

/// `searchString`: open PRs I am asked to review, in `org` when given.
pub fn review_search(login: &str, org: Option<&str>) -> String {
    format!(
        "is:pr is:open archived:false review-requested:{login}{} sort:updated-desc",
        org.map_or_else(String::new, |obj| format!(" org:{obj}"))
    )
}

/// `pageSizeFor`.
pub fn page_size_for(count: usize) -> usize {
    MAX_PAGE_SIZE.min(1.max(count + PAGE_HEADROOM))
}

/// `new Date(ms).toISOString()`; none for a year JavaScript writes with a sign.
pub fn iso(ms: i64) -> Option<String> {
    let days = ms.div_euclid(86_400_000);
    let rest = ms.rem_euclid(86_400_000);
    let zero = days + 719_468;
    let era = zero.div_euclid(146_097);
    let doe = zero.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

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

/// `parseJson`: a body that is not JSON, or that TypeScript's parser would read differently from this one.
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

/// `stringField(objectField(o, a) ?? {}, b)`.
fn nested(obj: &Obj, arg: &str, byte: &str) -> Option<String> {
    object(obj.get(arg)).and_then(|name_n| owned(name_n, byte))
}

/// `nodes(connection)`: the objects in a GraphQL connection's `nodes`.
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

/// A JSON integer JavaScript prints as `serde_json` does.
fn exact(name_n: &serde_json::Number) -> Result<i64, Bad> {
    name_n
        .as_i64()
        .filter(|index| index.abs() <= SAFE)
        .ok_or(Bad::Unsupported)
}

/// `stripControl`.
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

/// `rollupState`: the head commit's rollup state, read as `prs-refresh.ts` does (the first node, object or not).
fn rollup_state(node: &Obj) -> Option<String> {
    let first = object(node.get("commits"))?
        .get("nodes")?
        .as_array()?
        .first()?;
    let rollup = object(object(Some(first))?.get("commit")?.get("statusCheckRollup"))?;

    owned(rollup, "state")
}

/// `headCommit`: the first object node's commit.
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

/// `cutShort`: the connection's page info says it was cut.
fn cut_short(connection: Option<&Value>, flag: &str) -> bool {
    object(connection)
        .and_then(|ch| object(ch.get("pageInfo")))
        .and_then(|index| index.get(flag))
        == Some(&Value::Bool(true))
}

/// `headPushedAt`: the later of the head's commit time and its first check's start.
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

/// What a detail node's `mapPr` and `rowOf` read.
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
pub fn is_index(key_k: &str) -> bool {
    !key_k.is_empty()
        && key_k.bytes().all(|byte| byte.is_ascii_digit())
        && (key_k == "0" || !key_k.starts_with('0'))
}

/// `activityOf`: each bot login's newest review or comment time, in the order JavaScript's `Object.fromEntries` lists them.
fn activity_of(view: &View) -> Result<Option<Obj>, Bad> {
    let mut events: Vec<(&str, &str)> = Vec::new();
    let reviews = view
        .reviews
        .iter()
        .map(|result| (&result.author, result.submitted_at.as_deref()));
    let comments = view
        .comments
        .iter()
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

/// `ciFromRollup`.
fn ci_from_rollup(state: Option<&str>) -> &'static str {
    match state {
        Some("SUCCESS") => "success",
        Some("FAILURE" | "ERROR") => "failure",
        Some("PENDING" | "EXPECTED") => "pending",
        _ => "none",
    }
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

/// `rowOf`: one detail node as a row; none for a node with no URL or number.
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
    row.insert("ci".into(), json!(ci_from_rollup(state.as_deref())));
    row.insert(
        "decision".into(),
        json!(text(node, "reviewDecision").unwrap_or("")),
    );
    row.insert(
        "bots".into(),
        Value::Array(reviewer_statuses(&module.view, url)?),
    );

    if let Some(string) = module.merge_state.filter(|string| !string.is_empty()) {
        row.insert("mergeState".into(), json!(string));
    }
    let failing = failing_checks(&module.view.checks);

    if !failing.is_empty() {
        row.insert("failing".into(), json!(failing));
    }

    if state.as_deref() == Some("PENDING") {
        row.insert("pending".into(), json!(pending_checks(&module.view.checks)));
    }

    if module.human > 0 {
        row.insert("humanThreads".into(), json!(module.human));
    }

    if module.bot > 0 {
        row.insert("botThreads".into(), json!(module.bot));
    }

    for (key, from) in [("branch", "headRefName"), ("base", "baseRefName")] {
        if let Some(val) = text(node, from).filter(|val| !val.is_empty()) {
            row.insert(key.into(), json!(val));
        }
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

    if let Some(val) = module.head.filter(|val| !val.is_empty()) {
        row.insert("head".into(), json!(val));
    }

    if let Some(val) = module.pushed_at.filter(|val| !val.is_empty()) {
        row.insert("headPushedAt".into(), json!(val));
    }

    if cut_short(contexts(node), "hasNextPage") {
        row.insert("checksCut".into(), json!(true));
    }

    if let Some(arg) = activity_of(&module.view)? {
        row.insert("activity".into(), Value::Object(arg));
    }

    Ok(Some(Value::Object(row)))
}

/// `mergedRowOf`: a recently merged PR as a row.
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

/// `searchFromGraphql`.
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

/// `rowsFromDetails`.
pub fn rows_from_details(out: &str) -> Result<Vec<Value>, Bad> {
    let body = parse_json(out)?;
    let list = object(object(Some(&body)).and_then(|byte| byte.get("data")))
        .and_then(|dir| dir.get("nodes"))
        .and_then(Value::as_array);
    let Some(list) = list else {
        return Err(Bad::Error(
            first_error(&body).unwrap_or_else(|| "GitHub reply had no pull requests".to_owned()),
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
}

/// `rollupOf` in `prlist-probe.ts`.
fn probe_rollup(node: &Obj) -> Option<String> {
    let last = object(node.get("commits"))?
        .get("nodes")?
        .as_array()?
        .first()?;
    let state = object(object(Some(last))?.get("commit")?.get("statusCheckRollup"))?;

    owned(state, "state")
}

/// `parseProbe`.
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
    let lines: Vec<String> = list
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|name_n| {
            let url = text(name_n, "url")?;
            let state = probe_rollup(name_n).unwrap_or_default();

            Some(format!(
                "{url} {} {state}",
                text(name_n, "updatedAt").unwrap_or("")
            ))
        })
        .collect();
    let count = lines.len();

    Ok(Probe {
        signature: sorted16(lines, false).join("\n"),
        count,
    })
}

/// A string member of a review-search node: absent and null are the same to TypeScript, any other type is left to it.
fn review_strings(obj: &Obj, keys: &[&str]) -> Result<(), Bad> {
    for key_k in keys {
        if obj
            .get(*key_k)
            .is_some_and(|val| !val.is_string() && !val.is_null())
        {
            return Err(Bad::Unsupported);
        }
    }

    Ok(())
}

/// A string-or-absent `login` of an author object that may be null.
fn login_of(author: Option<&Value>) -> Result<Option<String>, Bad> {
    match author {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(arg)) => match arg.get("login") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(string)) => Ok(Some(string.clone())),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

/// `nodes` of a review-search connection: absent or null is empty.
fn raw_nodes(connection: Option<&Value>) -> Result<Vec<&Value>, Bad> {
    match connection {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Object(ch)) => match ch.get("nodes") {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(arg)) => Ok(arg.iter().collect()),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

fn raw_object(val: &Value) -> Result<&Obj, Bad> {
    val.as_object().ok_or(Bad::Unsupported)
}

/// `requestedOf`: whether `me` is named directly, and the teams that are.
fn requested_of(node: &Obj, me: &str) -> Result<(bool, Vec<String>), Bad> {
    let mut direct = false;
    let mut teams = Vec::new();

    for name_n in raw_nodes(node.get("reviewRequests"))? {
        let result = match raw_object(name_n)?.get("requestedReviewer") {
            None | Some(Value::Null) => continue,
            Some(result) => raw_object(result)?,
        };

        review_strings(result, &["login", "slug"])?;

        if let Some(login) = text(result, "login") {
            if !login.is_ascii() || !me.is_ascii() {
                return Err(Bad::Unsupported);
            }
            direct |= login.eq_ignore_ascii_case(me);
        }

        if let Some(slug) = text(result, "slug").filter(|string| !string.is_empty()) {
            let org = match result.get("organization") {
                None | Some(Value::Null) => String::new(),
                Some(Value::Object(obj)) => {
                    review_strings(obj, &["login"])?;
                    owned(obj, "login").unwrap_or_default()
                }
                Some(_) => return Err(Bad::Unsupported),
            };
            let team = format!("{org}/{slug}");

            teams.push(team.strip_prefix('/').unwrap_or(&team).to_owned());
        }
    }

    Ok((direct, teams))
}

fn raw_checks(rollup: &Obj) -> Result<Vec<Check>, Bad> {
    raw_nodes(rollup.get("contexts"))?
        .into_iter()
        .map(|name_n| {
            let name_n = raw_object(name_n)?;

            review_strings(
                name_n,
                &[
                    "name",
                    "context",
                    "conclusion",
                    "state",
                    "detailsUrl",
                    "targetUrl",
                ],
            )?;

            // a null status is defined to TypeScript, which then reads it as a finished check run
            if name_n.get("status").is_some_and(|val| !val.is_string()) {
                return Err(Bad::Unsupported);
            }

            Ok(check_of(name_n))
        })
        .collect()
}

/// The head commit's rollup of a review-search node.
fn raw_rollup(node: &Obj) -> Result<Option<&Obj>, Bad> {
    let Some(Value::Object(first)) = raw_nodes(node.get("commits"))?.into_iter().next() else {
        return Ok(None);
    };

    match first.get("commit") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(ch)) => match ch.get("statusCheckRollup") {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Object(result)) => Ok(Some(result)),
            Some(_) => Err(Bad::Unsupported),
        },
        Some(_) => Err(Bad::Unsupported),
    }
}

/// The reviews and comments of a review-search node.
fn raw_view(node: &Obj, checks: Vec<Check>, threads: &[Thread]) -> Result<View, Bad> {
    let mut requests = Vec::new();

    for name_n in raw_nodes(node.get("reviewRequests"))? {
        if let Some(Value::Object(result)) = raw_object(name_n)?.get("requestedReviewer")
            && let Some(login) = text(result, "login").filter(|line| !line.is_empty())
        {
            requests.push(Request {
                login: Some(login.to_owned()),
                name: None,
            });
        }
    }
    let mut reviews = Vec::new();

    for name_n in raw_nodes(node.get("latestReviews"))? {
        let name_n = raw_object(name_n)?;

        review_strings(name_n, &["state", "submittedAt", "url"])?;
        reviews.push(Review {
            author: Author {
                login: login_of(name_n.get("author"))?,
                kind: None,
            },
            state: owned(name_n, "state"),
            submitted_at: owned(name_n, "submittedAt"),
            url: owned(name_n, "url"),
        });
    }
    let mut comments = Vec::new();

    for name_n in raw_nodes(node.get("comments"))? {
        let name_n = raw_object(name_n)?;

        review_strings(name_n, &["body", "createdAt", "url"])?;
        comments.push(Comment {
            author: Author {
                login: login_of(name_n.get("author"))?,
                kind: None,
            },
            body: owned(name_n, "body"),
            created_at: owned(name_n, "createdAt"),
            url: owned(name_n, "url"),
        });
    }
    let counts = count_threads(threads);

    Ok(View {
        requests,
        reviews,
        comments,
        checks,
        copilot_threads: counts.copilot,
        rabbit_threads: counts.rabbit,
    })
}

/// The review threads of a review-search node.
fn raw_threads(node: &Obj) -> Result<Vec<Thread>, Bad> {
    let mut threads = Vec::new();

    for item in raw_nodes(node.get("reviewThreads"))? {
        let item = raw_object(item)?;
        let Some(Value::Bool(resolved)) = item.get("isResolved") else {
            return Err(Bad::Unsupported);
        };
        let login = match raw_nodes(item.get("comments"))?.into_iter().next() {
            Some(Value::Object(ch)) => login_of(ch.get("author"))?,
            None | Some(Value::Null) => None,
            Some(_) => return Err(Bad::Unsupported),
        };

        threads.push(Thread {
            resolved: *resolved,
            login: login.unwrap_or_default(),
            kind: None,
        });
    }

    Ok(threads)
}

/// `reviewsOf`: each reviewer's latest review as a row keeps it: who, what they said, when, and the commit they reviewed.
fn reviews_of(node: &Obj) -> Result<Vec<Value>, Bad> {
    let mut out = Vec::new();

    for name_n in raw_nodes(node.get("latestReviews"))? {
        let name_n = raw_object(name_n)?;
        let mut review = Obj::new();

        review.insert(
            "author".into(),
            json!(login_of(name_n.get("author"))?.unwrap_or_default()),
        );
        review.insert(
            "state".into(),
            json!(owned(name_n, "state").unwrap_or_default()),
        );

        if let Some(at) = owned(name_n, "submittedAt").filter(|arg| !arg.is_empty()) {
            review.insert("submittedAt".into(), json!(at));
        }
        let oid = match name_n.get("commit") {
            None | Some(Value::Null) => None,
            Some(Value::Object(ch)) => match ch.get("oid") {
                None | Some(Value::Null) => None,
                Some(Value::String(string)) => Some(string.as_str()),
                Some(_) => return Err(Bad::Unsupported),
            },
            Some(_) => return Err(Bad::Unsupported),
        };

        if let Some(oid) = oid.filter(|obj| !obj.is_empty()) {
            review.insert("commit".into(), json!(oid));
        }
        out.push(Value::Object(review));
    }

    Ok(out)
}

/// `rowFromNode`: one review-search node as a row.
fn review_row(node: &Obj, me: &str) -> Result<Value, Bad> {
    review_strings(
        node,
        &[
            "mergeable",
            "reviewDecision",
            "headRefOid",
            "headRefName",
            "baseRefName",
        ],
    )?;
    let (direct, teams) = requested_of(node, me)?;
    let rollup = raw_rollup(node)?;

    if let Some(result) = rollup {
        review_strings(result, &["state"])?;
    }
    let state = rollup.and_then(|result| owned(result, "state"));
    let checks = rollup.map_or(Ok(Vec::new()), raw_checks)?;
    let view = raw_view(node, checks, &raw_threads(node)?)?;
    let url = text(node, "url").ok_or(Bad::Unsupported)?;
    let repo = object(node.get("repository"))
        .and_then(|result| owned(result, "nameWithOwner"))
        .ok_or(Bad::Unsupported)?;
    let number = exact(
        node.get("number")
            .and_then(Value::as_number)
            .ok_or(Bad::Unsupported)?,
    )?;
    let Some(Value::Bool(draft)) = node.get("isDraft") else {
        return Err(Bad::Unsupported);
    };
    let is_direct = direct || teams.is_empty();
    let mut row = Obj::new();

    row.insert("repo".into(), json!(repo));
    row.insert("number".into(), json!(number));
    row.insert(
        "title".into(),
        json!(text(node, "title").ok_or(Bad::Unsupported)?),
    );
    row.insert("url".into(), json!(url));
    row.insert(
        "author".into(),
        json!(login_of(node.get("author"))?.unwrap_or_default()),
    );
    row.insert("draft".into(), json!(draft));
    row.insert(
        "updatedAt".into(),
        json!(text(node, "updatedAt").ok_or(Bad::Unsupported)?),
    );
    row.insert("ci".into(), json!(ci_from_rollup(state.as_deref())));
    row.insert("bots".into(), Value::Array(reviewer_statuses(&view, url)?));
    row.insert(
        "group".into(),
        json!(if is_direct { "direct" } else { "team" }),
    );

    if let Some(val) = text(node, "headRefOid").filter(|val| !val.is_empty()) {
        row.insert("head".into(), json!(val));
    }

    if rollup.is_some_and(|result| cut_short(result.get("contexts"), "hasNextPage")) {
        row.insert("checksCut".into(), json!(true));
    }

    if state.as_deref() == Some("PENDING") {
        row.insert("pending".into(), json!(pending_checks(&view.checks)));
    }

    for (key, from) in [
        ("mergeable", "mergeable"),
        ("branch", "headRefName"),
        ("base", "baseRefName"),
    ] {
        if let Some(val) = text(node, from).filter(|val| !val.is_empty()) {
            row.insert(key.into(), json!(val));
        }
    }

    match node.get("isCrossRepository") {
        None | Some(Value::Null | Value::Bool(false)) => {}
        Some(Value::Bool(true)) => {
            row.insert("crossRepo".into(), json!(true));
        }
        Some(_) => return Err(Bad::Unsupported),
    }

    if let Some(val) = text(node, "reviewDecision").filter(|val| !val.is_empty()) {
        row.insert("decision".into(), json!(val));
    }

    if !is_direct {
        row.insert("via".into(), json!(teams.join(", ")));
    }
    let reviews = reviews_of(node)?;

    if !reviews.is_empty() {
        row.insert("reviews".into(), Value::Array(reviews));
    }

    Ok(Value::Object(row))
}

/// `rowsFromReviews`: rows from one review search's reply.
pub fn rows_from_reviews(out: &str, me: &str) -> Result<Vec<Value>, Bad> {
    let Ok(body) = serde_json::from_str::<Value>(out) else {
        return Err(Bad::Unsupported);
    };
    let list = match body
        .get("data")
        .and_then(|dir| dir.get("search"))
        .and_then(|string| string.get("nodes"))
    {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(arg)) => arg.iter().collect(),
        Some(_) => return Err(Bad::Unsupported),
    };
    let mut rows = Vec::new();

    for name_n in list {
        let name_n = raw_object(name_n)?;
        let numbered = matches!(name_n.get("number"), Some(Value::Number(_)));
        let repository = name_n
            .get("repository")
            .is_some_and(|result| !result.is_null());

        if numbered && repository {
            rows.push(review_row(name_n, me)?);
        }
    }

    Ok(rows)
}

/// A row's `updatedAt` as `Date.parse` reads a plain `YYYY-MM-DDTHH:MM:SSZ` time, in seconds; any other shape is left to TypeScript.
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
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let yoe = year.rem_euclid(400);
    let doy = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;

    Ok(days * 86_400 + hour * 3600 + minute * 60 + sec)
}

/// `mergeRows`: rows deduplicated by URL (the first place, the last row), newest update first.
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

/// `filterOrgs`: only rows in `orgs`; no orgs means every owner.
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

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_clock_prints_as_to_iso_string_does() {
        assert_eq!(iso(0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(
            iso(1_800_000_000_123).as_deref(),
            Some("2027-01-15T08:00:00.123Z")
        );
        assert_eq!(
            iso(951_782_400_000).as_deref(),
            Some("2000-02-29T00:00:00.000Z")
        );
    }

    #[test]
    fn a_probe_signature_sorts_its_lines_and_counts_the_prs() {
        let reply = r#"{"data":{"search":{"nodes":[
            {"url":"u2","updatedAt":"t","commits":{"nodes":[{"commit":{"statusCheckRollup":{"state":"PENDING"}}}]}},
            {"url":"u1"},{"nope":1}]}}}"#;

        assert_eq!(
            parse_probe(reply),
            Ok(Probe {
                signature: "u1  \nu2 t PENDING".to_owned(),
                count: 2
            })
        );
    }

    #[test]
    fn a_reply_without_data_fails_with_githubs_first_error() {
        assert_eq!(
            search_from_graphql(r#"{"errors":[{"message":"Bad credentials"}]}"#),
            Err(Bad::Error("Bad credentials".to_owned()))
        );
        assert_eq!(
            rows_from_details("{}"),
            Err(Bad::Error("GitHub reply had no pull requests".to_owned()))
        );
        assert_eq!(
            parse_probe("<html>"),
            Err(Bad::Error("GitHub reply was not JSON".to_owned()))
        );
    }

    #[test]
    fn an_open_pr_is_a_row_in_the_order_typescript_writes_its_keys() {
        let reply = r#"{"data":{"nodes":[{"number":7,"url":"https://github.com/a/b/pull/7","title":"T\u0007","isDraft":false,
            "updatedAt":"2026-01-01T00:00:00Z","reviewDecision":null,"mergeable":"MERGEABLE","mergeStateStatus":"CLEAN",
            "headRefName":"feat","baseRefName":"main","isCrossRepository":false,"author":{"login":"me"},
            "repository":{"nameWithOwner":"a/b"},
            "commits":{"nodes":[{"commit":{"committedDate":"2026-01-01T00:00:00Z","statusCheckRollup":{"state":"PENDING","contexts":{"pageInfo":{"hasNextPage":false},"nodes":[{"__typename":"CheckRun","name":"build","status":"IN_PROGRESS","startedAt":"2026-01-01T00:01:00Z"}]}}}}]},
            "reviewThreads":{"nodes":[{"isResolved":false,"comments":{"nodes":[{"author":{"login":"bob","__typename":"User"}}]}}]},
            "latestReviews":{"nodes":[{"author":{"login":"coderabbitai","__typename":"Bot"},"state":"APPROVED","submittedAt":"2026-01-01T00:02:00Z","url":"r"}]}},
            null,{"title":"no url"}]}}"#;
        let rows = rows_from_details(reply).unwrap();

        assert_eq!(
            serde_json::to_string(&rows).unwrap(),
            r#"[{"repo":"a/b","number":7,"title":"T","url":"https://github.com/a/b/pull/7","author":"me","draft":false,"updatedAt":"2026-01-01T00:00:00Z","ci":"pending","decision":"","bots":[{"name":"Copilot","state":"none","url":"https://github.com/a/b/pull/7"},{"name":"CodeRabbit","state":"reviewed","url":"r"}],"mergeState":"CLEAN","pending":["build"],"humanThreads":1,"branch":"feat","base":"main","mergeable":"MERGEABLE","headPushedAt":"2026-01-01T00:01:00Z","activity":{"coderabbitai":"2026-01-01T00:02:00Z"}}]"#
        );
    }

    #[test]
    fn a_number_javascript_would_print_differently_is_left_to_typescript() {
        let reply = r#"{"data":{"nodes":[{"number":7.5,"url":"u"}]}}"#;

        assert_eq!(rows_from_details(reply), Err(Bad::Unsupported));
    }

    #[test]
    fn merged_rows_keep_only_merged_prs_and_the_merge_time() {
        let reply = r#"{"data":{"search":{"nodes":[{"id":"A"},{"x":1},{"id":"B"}]},"recent":{"nodes":[
            {"number":3,"url":"u3","title":"t","state":"MERGED","updatedAt":"u","mergedAt":"m","author":{"login":"me"},"repository":{"nameWithOwner":"a/b"}},
            {"number":4,"url":"u4","state":"CLOSED"}]}}}"#;
        let found = search_from_graphql(reply).unwrap();

        assert_eq!(found.ids, vec!["A", "B"]);
        assert_eq!(
            serde_json::to_string(&found.merged).unwrap(),
            r#"[{"repo":"a/b","number":3,"title":"t","url":"u3","author":"me","draft":false,"updatedAt":"m","merged":true}]"#
        );
    }

    #[test]
    fn review_rows_are_deduplicated_by_url_and_ordered_newest_first() {
        let row = |url: &str, at: &str| json!({"url": url, "updatedAt": at});
        let merged = merge_rows(vec![
            vec![
                row("a", "2026-01-01T00:00:00Z"),
                row("b", "2026-01-03T00:00:00Z"),
            ],
            vec![row("a", "2026-01-02T00:00:00Z")],
        ])
        .unwrap();

        assert_eq!(
            merged,
            vec![
                row("b", "2026-01-03T00:00:00Z"),
                row("a", "2026-01-02T00:00:00Z")
            ]
        );
        assert_eq!(
            merge_rows(vec![vec![row("a", "later")]]),
            Err(Bad::Unsupported)
        );
    }

    #[test]
    fn a_team_review_names_the_team_and_a_direct_one_does_not() {
        let reply = r#"{"data":{"search":{"nodes":[
          {"number":1,"title":"t","url":"u","isDraft":false,"updatedAt":"2026-01-01T00:00:00Z","repository":{"nameWithOwner":"a/b"},"author":null,
           "reviewRequests":{"nodes":[{"requestedReviewer":{"__typename":"Team","slug":"core","organization":{"login":"Acme"}}}]},
           "reviewThreads":{"nodes":[]},"commits":{"nodes":[]}},
          {"number":2,"title":"t","url":"v","isDraft":true,"updatedAt":"2026-01-01T00:00:00Z","repository":{"nameWithOwner":"a/b"},
           "reviewRequests":{"nodes":[{"requestedReviewer":{"__typename":"User","login":"Me"}}]},"commits":null},
          {"__typename":"Issue"}]}}}"#;
        let rows = rows_from_reviews(reply, "me").unwrap();
        let groups: Vec<_> = rows
            .iter()
            .map(|result| (result["group"].clone(), result.get("via").cloned()))
            .collect();

        assert_eq!(
            groups,
            vec![
                (json!("team"), Some(json!("Acme/core"))),
                (json!("direct"), None)
            ]
        );
    }
}
