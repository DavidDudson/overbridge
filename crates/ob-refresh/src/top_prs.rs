//! The claimed pull requests of `top refresh`, with the REST merge check.
//!
//! Every read is a time-limited `gh` call run in the repo's worktree, through the injected [`Gh`].
//! A PR that cannot be read, or a reply this cannot print back as JavaScript does, leaves the command to the caller as `None`.

use std::path::Path;
use std::time::Duration;

use jiff::Timestamp;
use ob_ids::{GithubTarget, GithubUrl};
use ob_job::ci::{self, Usual};
use ob_prlist::{
    Author, Bots, Check, Comment, JobState, Request, Review, ReviewerView, Thread, Unresolved,
};
use serde_json::Value;

use crate::job_needs::{self, Workflow};
use crate::prlist_refresh::Gh;
use crate::shared_read::{self, Shared};
use crate::top_json::{Json, Unserved};

/// The limit on one `gh` call.
const GH_LIMIT: Duration = Duration::from_mins(15);

/// How long a REST merge check that found no merge stands before the next one.
pub(crate) const REST_CHECK_MS: i64 = 300_000;

const VIEW_FIELDS: &str = "url,title,isDraft,updatedAt,state,headRefOid,mergeable,mergeStateStatus,reviewDecision,statusCheckRollup,reviewRequests,latestReviews,comments,labels,author";

const THREADS_QUERY: &str = "query($owner:String!,$repo:String!,$number:Int!){repository(owner:$owner,name:$repo){pullRequest(number:$number){reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved comments(first:1){nodes{author{__typename login}}}}}}}}";

const FAILED: [&str; 6] = [
    "FAILURE",
    "TIMED_OUT",
    "CANCELLED",
    "ACTION_REQUIRED",
    "STARTUP_FAILURE",
    "ERROR",
];

const PENDING: [&str; 6] = [
    "PENDING",
    "EXPECTED",
    "QUEUED",
    "IN_PROGRESS",
    "WAITING",
    "REQUESTED",
];

/// One claimed repo: its name, branch (none when released) and PR.
#[derive(Debug, Clone)]
pub(crate) struct Claim {
    pub repo: String,
    pub branch: Option<String>,
    pub pr: Option<u64>,
}

/// What the previous cache offers a refresh.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Previous<'a> {
    pub links: &'a [Json],
    pub branches: Option<&'a Json>,
}

/// What every claim's read shares.
#[derive(Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub bots: Bots,
    pub gh: &'a dyn Gh,
    pub meta: &'a Path,
    pub root: &'a Path,
    pub ws: &'a str,
    pub claims: &'a [Claim],
    pub old: Previous<'a>,
    pub shared: Shared<'a>,
    /** Read past what the server holds. */
    pub force: bool,
}

/// What one refresh learns from the claimed PRs before it builds the cache.
#[derive(Debug, Default)]
pub(crate) struct Gathered {
    pub links: Vec<Json>,
    pub kept: Vec<Json>,
    pub problems: Vec<String>,
    pub open: usize,
    pub merged: usize,
    pub draft: usize,
    pub active_at: Option<i64>,
    pub merged_heads: Vec<(String, String)>,
    pub stack_unmerged: usize,
    pub stack_ready: bool,
    pub unread: usize,
    /// The repos of the claims not read, whose rows are the last cache's.
    pub unread_repos: Vec<String>,
    /** Each claimed PR's view as the buttons see it: the reply, plus its thread counts. */
    pub views: Vec<(String, Option<Value>)>,
}

/// The stack layers of a claim: `(branch, pr)` bottom first; empty when the branch is in no stack.
fn layers_of(reader: &Reader<'_>, claim: &Claim) -> Vec<(String, Option<u64>)> {
    let stacks = ob_stacks::display_stacks(reader.root, &claim.repo).unwrap_or_default();
    let found = claim
        .branch
        .as_deref()
        .and_then(|branch| ob_stacks::containing(&stacks, branch));

    found.map_or_else(Vec::new, |stack| {
        stack
            .layers
            .iter()
            .map(|layer| (layer.branch.clone(), layer.pr))
            .collect()
    })
}

/// The trimmed stdout of a command that succeeded and printed something.
fn exec(reader: &Reader<'_>, cmd: &[String], dir: &Path) -> Option<String> {
    reader
        .gh
        .run_in(cmd, dir, GH_LIMIT)
        .filter(|done| done.ok && !done.stdout.is_empty())
        .map(|done| done.stdout)
}

fn pr_view(reader: &Reader<'_>, dir: &Path, number: u64) -> Option<Value> {
    let cmd: Vec<String> = [
        "gh",
        "pr",
        "view",
        &number.to_string(),
        "--json",
        VIEW_FIELDS,
    ]
    .iter()
    .map(|word| (*word).to_owned())
    .collect();
    let view: Value = serde_json::from_str(&exec(reader, &cmd, dir)?).ok()?;

    view.is_object().then_some(view)
}

fn text<'a>(view: &'a Value, key: &str) -> Option<&'a str> {
    view.get(key).and_then(Value::as_str)
}

/// A `status` key that is present, even as null, counts unless it is `COMPLETED`.
fn check_pending(check: &Value) -> bool {
    PENDING.contains(&text(check, "state").unwrap_or_default())
        || check
            .get("status")
            .is_some_and(|status| status.as_str() != Some("COMPLETED"))
}

fn checks_of(view: &Value) -> &[Value] {
    view.get("statusCheckRollup")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// The header's check counts and failing names, `CodeRabbit`'s left out; none when no other check ran.
fn check_summary(
    bots: Bots,
    checks: &[Value],
    workflows: &[Workflow],
    usual: &Usual,
) -> Option<Json> {
    let (mut passed, mut pending) = (0_u64, 0_u64);
    let mut failing: Vec<&str> = Vec::new();

    for check in checks {
        let name = text(check, "name")
            .or_else(|| text(check, "context"))
            .unwrap_or_default();

        if bots.is_advisory(name) {
            continue;
        }

        if check_failed(check) {
            failing.push(name);
        } else if check_pending(check) {
            pending = pending.saturating_add(1);
        } else if check_passed(check) {
            passed = passed.saturating_add(1);
        }
    }

    (passed > 0 || pending > 0 || !failing.is_empty()).then(|| {
        Json::Obj(vec![
            pair("passed", int(passed)),
            pair("pending", int(pending)),
            pair(
                "failing",
                Json::Arr(
                    failing
                        .into_iter()
                        .map(|name| Json::Str(name.to_owned()))
                        .collect(),
                ),
            ),
            pair("jobs", Json::Arr(jobs_of(bots, checks, workflows, usual))),
        ])
    })
}

/// Each check but `CodeRabbit`'s, in the order GitHub lists them.
fn jobs_of(bots: Bots, checks: &[Value], workflows: &[Workflow], usual: &Usual) -> Vec<Json> {
    let listed: Vec<(&Value, &str, JobState)> = checks
        .iter()
        .filter_map(|check| {
            let name = text(check, "name").or_else(|| text(check, "context"))?;
            let state = JobState::of(
                text(check, "status"),
                text(check, "conclusion"),
                text(check, "state"),
            )?;

            (!bots.is_advisory(name)).then_some((check, name, state))
        })
        .collect();
    let named: Vec<(&str, &str)> = listed
        .iter()
        .map(|(check, name, _)| (text(check, "workflowName").unwrap_or_default(), *name))
        .collect();

    listed
        .iter()
        .zip(job_needs::needs(workflows, &named))
        .zip(job_needs::tails(workflows, &named, usual))
        .map(|(((check, name, state), needs), tail)| {
            let workflow = text(check, "workflowName").unwrap_or_default();
            let expected = usual.get(workflow).and_then(|jobs| jobs.get(*name));
            let unfinished = matches!(
                state,
                JobState::Queued | JobState::Running | JobState::Waiting
            );
            let times = tail
                .filter(|_| unfinished)
                .map(|tail| {
                    [
                        expected.map(|ms| pair("expectedMs", int(*ms))),
                        (tail > 0).then(|| pair("tailMs", int(tail))),
                    ]
                })
                .into_iter()
                .flatten()
                .flatten();

            job_row(check, name, *state, needs, times)
        })
        .collect()
}

fn job_row(
    check: &Value,
    name: &str,
    state: JobState,
    needs: Vec<String>,
    times: impl Iterator<Item = (String, Json)>,
) -> Json {
    // `gh` prints year 1 for a time that has not come
    let time = |key: &str| text(check, key).and_then(date_ms).filter(|ms| *ms > 0);
    let link = text(check, "detailsUrl").or_else(|| text(check, "targetUrl"));
    let workflow = text(check, "workflowName").filter(|found| !found.is_empty());
    let mut row = vec![pair("name", Json::Str(name.to_owned()))];

    row.extend(workflow.map(|found| pair("workflow", Json::Str(found.to_owned()))));
    row.push(pair("state", Json::Str(state.name().to_owned())));
    row.extend(
        link.filter(|found| !found.is_empty())
            .map(|found| pair("url", Json::Str(found.to_owned()))),
    );
    row.extend(time("startedAt").map(|ms| pair("startedAt", Json::Int(ms.to_string()))));
    row.extend(time("completedAt").map(|ms| pair("completedAt", Json::Int(ms.to_string()))));
    row.extend(times);

    if !needs.is_empty() {
        row.push(pair(
            "needs",
            Json::Arr(needs.into_iter().map(Json::Str).collect()),
        ));
    }

    Json::Obj(row)
}

// Unchecked git spawn: git goes through the injected argv runner that gh uses: time-limited there, not counted
/// The workflow files of commit `head`, from the worktree; none when the commit is not there.
fn workflows_at(reader: &Reader<'_>, dir: &Path, view: &Value) -> Vec<Workflow> {
    let actions = checks_of(view)
        .iter()
        .any(|check| text(check, "workflowName").is_some_and(|name| !name.is_empty()));
    let head = text(view, "headRefOid")
        .filter(|oid| !oid.is_empty() && oid.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let Some(head) = head.filter(|_| actions) else {
        return Vec::new();
    };
    let git = |args: &[&str]| {
        let cmd: Vec<String> = std::iter::once("git")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();

        exec(reader, &cmd, dir)
    };
    job_needs::at(git, head)
}

fn check_failed(check: &Value) -> bool {
    FAILED.contains(&text(check, "conclusion").unwrap_or_default())
        || FAILED.contains(&text(check, "state").unwrap_or_default())
}

fn check_passed(check: &Value) -> bool {
    matches!(text(check, "conclusion"), Some("SUCCESS" | "NEUTRAL"))
        || text(check, "state") == Some("SUCCESS")
}

fn conflicting(view: &Value) -> bool {
    text(view, "mergeable") == Some("CONFLICTING")
        || text(view, "mergeStateStatus") == Some("DIRTY")
}

fn classify(view: &Value) -> &'static str {
    let state = text(view, "state");

    if state == Some("MERGED") {
        return "merged";
    }

    if state == Some("CLOSED") {
        return "closed";
    }
    let checks = checks_of(view);
    let merge_state = text(view, "mergeStateStatus");

    if checks.iter().any(check_failed) {
        return "failing";
    }

    if conflicting(view) {
        return "conflict";
    }

    if checks.iter().any(check_pending) {
        return "pending";
    }

    if view.get("isDraft").and_then(Value::as_bool) == Some(true) || merge_state == Some("DRAFT") {
        return "blocked";
    }

    match merge_state {
        Some("CLEAN" | "HAS_HOOKS") => "mergeable",
        Some("BLOCKED" | "BEHIND" | "UNSTABLE") => "pending",
        Some(_) | None if text(view, "mergeable") == Some("MERGEABLE") => "pending",
        Some(_) | None => "unknown",
    }
}

/// An ISO stamp in milliseconds; none for text JavaScript's `Date.parse` would not read.
fn date_ms(text_value: &str) -> Option<i64> {
    let stamp: Timestamp = text_value.parse().ok()?;

    Some(stamp.as_millisecond())
}

fn string_of(view: &Value, key: &str) -> Option<String> {
    text(view, key).map(str::to_owned)
}

fn author_of(node: &Value) -> Author {
    let author = node.get("author");

    Author {
        login: author.and_then(|found| string_of(found, "login")),
        kind: author.and_then(|found| string_of(found, "type")),
    }
}

/// The reviewer-status view of a `gh pr view --json` reply.
fn reviewer_view(view: &Value, unresolved: Unresolved) -> ReviewerView {
    let list = |key: &str| {
        view.get(key)
            .and_then(Value::as_array)
            .map_or(&[][..], Vec::as_slice)
    };

    ReviewerView {
        review_requests: list("reviewRequests")
            .iter()
            .map(|node| Request {
                login: string_of(node, "login"),
                name: string_of(node, "name"),
            })
            .collect(),
        latest_reviews: list("latestReviews")
            .iter()
            .map(|node| Review {
                author: author_of(node),
                state: string_of(node, "state"),
                submitted_at: string_of(node, "submittedAt"),
                url: string_of(node, "url"),
            })
            .collect(),
        comments: list("comments")
            .iter()
            .map(|node| Comment {
                author: author_of(node),
                body: string_of(node, "body"),
                created_at: string_of(node, "createdAt"),
                url: string_of(node, "url"),
            })
            .collect(),
        checks: checks_of(view)
            .iter()
            .map(|node| Check {
                name: string_of(node, "name"),
                context: string_of(node, "context"),
                status: string_of(node, "status"),
                conclusion: string_of(node, "conclusion"),
                state: string_of(node, "state"),
                details_url: string_of(node, "detailsUrl"),
                target_url: string_of(node, "targetUrl"),
                started_at: string_of(node, "startedAt"),
            })
            .collect(),
        unresolved,
    }
}

/// The `gh api graphql` call listing a PR's review threads; none when `url` is not a GitHub PR URL.
fn threads_command(url: &str) -> Option<Vec<String>> {
    let found = url.parse::<GithubUrl>().ok()?;
    let GithubTarget::Pull(number) = found.target() else {
        return None;
    };
    let repo = found.repo();

    Some(
        [
            "gh".to_owned(),
            "api".to_owned(),
            "graphql".to_owned(),
            "-f".to_owned(),
            format!("query={THREADS_QUERY}"),
            "-F".to_owned(),
            format!("owner={}", repo.owner().as_ref()),
            "-F".to_owned(),
            format!("repo={}", repo.name().as_ref()),
            "-F".to_owned(),
            format!("number={number}"),
        ]
        .to_vec(),
    )
}

/// Copilot's and `CodeRabbit`'s open threads, and people's when the list was not cut short.
struct ThreadCounts {
    bots: Unresolved,
    human: Option<u64>,
    /** Each bot with an open thread, in the order its first one appears. */
    unresolved: Vec<(&'static str, u64)>,
}

/// What [`pr_link`] made of the PR's threads.
enum Asked {
    /** The URL is not a GitHub PR's, so no query ran. */
    No,
    /** The view came with its counts, so no query ran. */
    Served(ThreadCounts),
    /** The query ran; its reply could not be read. */
    Failed,
    Counted(ThreadCounts),
}

fn parse_threads(bots: Bots, out: Option<&str>) -> Option<ThreadCounts> {
    let reply: Value = serde_json::from_str(out?).ok()?;
    let threads = reply.pointer("/data/repository/pullRequest/reviewThreads");
    let nodes = threads
        .and_then(|found| found.get("nodes"))
        .and_then(Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    let listed: Vec<Thread> = nodes
        .iter()
        .map(|node| {
            let author = node.pointer("/comments/nodes/0/author");

            Thread {
                resolved: node
                    .get("isResolved")
                    .is_some_and(|flag| !matches!(flag, Value::Null | Value::Bool(false))),
                opener: Author {
                    login: author.and_then(|found| string_of(found, "login")),
                    kind: author.and_then(|found| string_of(found, "__typename")),
                },
            }
        })
        .collect();
    let counts = bots.count_threads(&listed);
    let unresolved = listed
        .iter()
        .filter(|thread| !thread.resolved)
        .filter_map(|thread| bots.of(thread.opener.login_text()))
        .fold(Vec::<(&'static str, u64)>::new(), |mut out, bot| {
            if !out.iter().any(|(known, _)| *known == bot.name) {
                out.push((bot.name, counts.unresolved.of(bot)));
            }
            out
        });
    let more = threads
        .and_then(|found| found.pointer("/pageInfo/hasNextPage"))
        .and_then(Value::as_bool)
        == Some(true);

    Some(ThreadCounts {
        bots: counts.unresolved,
        human: (!more).then_some(counts.human),
        unresolved,
    })
}

/// The counts a server view carries; a `gh pr view` reply has none.
fn served_threads(bots: Bots, view: &Value) -> Option<ThreadCounts> {
    let held = view.get("unresolved")?;
    let count = |name: &str| held.get(name).and_then(Value::as_u64).unwrap_or_default();

    Some(ThreadCounts {
        bots: bots.all().map(|bot| (bot, count(bot.name))).collect(),
        human: view.get("humanUnresolved").and_then(Value::as_u64),
        unresolved: Vec::new(),
    })
}

fn int(number: u64) -> Json {
    Json::Int(number.to_string())
}

/// A JSON value as the cache prints it; none for a float or anything else JavaScript prints differently.
pub(crate) fn json_of(value: &Value) -> Option<Json> {
    Some(match value {
        Value::Null => Json::Null,
        Value::Bool(flag) => Json::Bool(*flag),
        Value::Number(number) => {
            let text_value = number.to_string();

            if text_value.contains(['.', 'e', 'E']) || text_value.len() > 15 {
                return None;
            }

            Json::Int(text_value)
        }
        Value::String(word) => Json::Str(word.clone()),
        Value::Array(items) => Json::Arr(items.iter().map(json_of).collect::<Option<_>>()?),
        Value::Object(fields) => Json::Obj(
            fields
                .iter()
                .map(|(key, item)| Some((key.clone(), json_of(item)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

fn pair(key: &str, value: Json) -> (String, Json) {
    (key.to_owned(), value)
}

/// The previous row of PR `number` of `repo`.
fn old_pr<'a>(old: &Previous<'a>, repo: &str, number: u64) -> Option<&'a Json> {
    old.links.iter().find_map(|link| {
        let info = link.get("pr")?;
        let same = info.get("repo").and_then(Json::as_str) == Some(repo)
            && info.get("number") == Some(&int(number));

        same.then_some(info)
    })
}

/// The progress bar's PR facts, in cache key order.
fn progress_facts(
    (bots, view): (Bots, &Value),
    status: &str,
    old: Option<&Json>,
    human: Option<u64>,
    (workflows, usual): (&[Workflow], &Usual),
) -> Option<Vec<(String, Json)>> {
    let checks = checks_of(view);
    let pending = checks.iter().any(check_pending);
    let mut facts = vec![
        pair("checksPending", Json::Bool(pending)),
        pair("hasChecks", Json::Bool(!checks.is_empty())),
    ];
    if let Some(summary) = check_summary(bots, checks, workflows, usual) {
        facts.push(pair("checks", summary));
    }
    let finished = checks
        .iter()
        .filter_map(|check| text(check, "completedAt").and_then(date_ms))
        .max();

    if let (Some(at), false) = (finished, pending) {
        facts.push(pair("ciAt", Json::Int(at.to_string())));
    }
    let head = view.get("headRefOid");
    let failed_head = if status == "failing" {
        head.and_then(json_of)
    } else {
        old.and_then(|found| found.get("ciFailedHead")).cloned()
    };
    let human_threads = human
        .map(int)
        .or_else(|| old.and_then(|found| found.get("humanThreads")).cloned());

    if let Some(decision) = view.get("reviewDecision") {
        facts.push(pair("decision", json_of(decision)?));
    }

    if let Some(count) = human_threads {
        facts.push(pair("humanThreads", count));
    }

    let flags = [
        ("behind", text(view, "mergeStateStatus") == Some("BEHIND")),
        ("conflicting", conflicting(view)),
    ];

    facts.extend(
        flags
            .into_iter()
            .filter(|(_, set)| *set)
            .map(|(key, _)| pair(key, Json::Bool(true))),
    );

    if let Some(oid) = head {
        facts.push(pair("head", json_of(oid)?));
    }

    if let Some(oid) = failed_head {
        facts.push(pair("ciFailedHead", oid));
    }

    Some(facts)
}

/// Where a PR row sits: its claim, worktree and stack.
struct At<'a> {
    claim: &'a Claim,
    dir: &'a Path,
    stack: &'a [u64],
}

/// One PR's row, with the thread counts read for it and its place in the stack.
fn pr_link(reader: &Reader<'_>, at: &At<'_>, number: u64, view: &Value) -> Option<(Json, Asked)> {
    let url = url_of(view)?;
    let asked = served_threads(reader.bots, view).map_or_else(
        || {
            threads_command(url).map_or(Asked::No, |cmd| {
                parse_threads(reader.bots, exec(reader, &cmd, at.dir).as_deref())
                    .map_or(Asked::Failed, Asked::Counted)
            })
        },
        Asked::Served,
    );

    let threads = match &asked {
        Asked::Served(counts) | Asked::Counted(counts) => Some(counts),
        Asked::No | Asked::Failed => None,
    };
    let bots = threads.map_or_else(Unresolved::default, |counts| counts.bots.clone());
    let human = threads.and_then(|counts| counts.human);
    let status = classify(view);
    let reviewers = reader
        .bots
        .statuses(&reviewer_view(view, bots), url, Timestamp::now());
    let mut info = vec![
        pair("repo", Json::Str(at.claim.repo.clone())),
        pair("number", int(number)),
        pair(
            "title",
            Json::Str(text(view, "title").unwrap_or_default().to_owned()),
        ),
        pair(
            "draft",
            Json::Bool(view.get("isDraft").and_then(Value::as_bool) == Some(true)),
        ),
        pair("dir", Json::Str(at.dir.display().to_string())),
        pair(
            "stack",
            Json::Arr(at.stack.iter().copied().map(int).collect()),
        ),
        pair(
            "reviewers",
            Json::Arr(reviewers.iter().map(json_of).collect::<Option<_>>()?),
        ),
    ];

    info.extend(progress_facts(
        (reader.bots, view),
        status,
        old_pr(&reader.old, &at.claim.repo, number),
        human,
        (
            &workflows_at(reader, at.dir, view),
            &ci::usual(reader.meta, &at.claim.repo),
        ),
    )?);

    if !at.stack.is_empty() {
        info.extend(layer_facts(at, number)?);
    }
    let label = if reader.claims.len() > 1 {
        format!("{} #{number}", at.claim.repo)
    } else {
        format!("PR #{number}")
    };

    let row = Json::Obj(vec![
        pair("label", Json::Str(label)),
        pair("url", Json::Str(url.to_owned())),
        pair("status", Json::Str(status.to_owned())),
        pair("pr", Json::Obj(info)),
    ]);

    Some((row, asked))
}

/// The reply with the thread counts read for it set on it.
fn counted(view: &Value, asked: &Asked) -> Value {
    let mut out = view.clone();
    let Value::Object(fields) = &mut out else {
        return out;
    };

    match asked {
        Asked::No | Asked::Served(_) => {}
        Asked::Failed => {
            fields.insert(
                "unresolved".to_owned(),
                Value::Object(serde_json::Map::new()),
            );
        }
        Asked::Counted(counts) => {
            let named = counts
                .unresolved
                .iter()
                .map(|(name, total)| ((*name).to_owned(), Value::from(*total)));

            fields.insert("unresolved".to_owned(), Value::Object(named.collect()));

            if let Some(people) = counts.human {
                fields.insert("humanUnresolved".to_owned(), Value::from(people));
            }
        }
    }

    out
}

/// The `layer` and `claimed` facts of a stacked PR.
fn layer_facts(at: &At<'_>, number: u64) -> Option<Vec<(String, Json)>> {
    let place = at
        .stack
        .iter()
        .position(|layer| *layer == number)
        .map_or(0, |index| index.saturating_add(1));
    let layer = Json::Obj(vec![
        pair("n", int(u64::try_from(place).ok()?)),
        pair("of", int(u64::try_from(at.stack.len()).ok()?)),
    ]);

    Some(vec![
        pair("layer", layer),
        pair("claimed", Json::Bool(at.claim.pr == Some(number))),
    ])
}

fn url_of(view: &Value) -> Option<&str> {
    text(view, "url").filter(|url| !url.is_empty())
}

/// A claim's PR views, read once each.
struct Views<'a> {
    reader: &'a Reader<'a>,
    dir: &'a Path,
    seen: Vec<(u64, Option<Value>)>,
}

impl Views<'_> {
    fn of(&mut self, number: u64) -> Option<Value> {
        if let Some((_, known)) = self.seen.iter().find(|(known, _)| *known == number) {
            return known.clone();
        }
        let read = pr_view(self.reader, self.dir, number);

        self.seen.push((number, read.clone()));

        read
    }
}

/// The views of a claim's PRs the server answers for, all from one call.
fn shared_views(reader: &Reader<'_>, repo: &str, numbers: &[u64]) -> Vec<(u64, Option<Value>)> {
    ob_config::registry(reader.root)
        .into_iter()
        .find(|(name, _)| name == repo)
        .map_or_else(Vec::new, |(_, slug)| {
            shared_read::pr_views(reader.shared, &slug, numbers, reader.force)
                .into_iter()
                .collect()
        })
}

/// One claim's PRs; none when a reply cannot be printed back as JavaScript does.
fn read_claim(reader: &Reader<'_>, gathered: &mut Gathered, claim: &Claim) -> Option<()> {
    let claimed = claim.pr?;
    let dir = reader.root.join(reader.ws).join(&claim.repo);
    let layers = layers_of(reader, claim);
    let numbers: std::collections::BTreeSet<u64> = layers
        .iter()
        .filter_map(|(_, pr)| *pr)
        .chain([claimed])
        .collect();
    let mut views = Views {
        reader,
        dir: &dir,
        seen: shared_views(
            reader,
            &claim.repo,
            &numbers.into_iter().collect::<Vec<_>>(),
        ),
    };
    let view = views.of(claimed);
    let all: Vec<u64> = if layers.len() > 1 {
        layers.iter().filter_map(|(_, pr)| *pr).collect()
    } else {
        Vec::new()
    };
    let stack: Vec<u64> = if all.len() > 1 && all.contains(&claimed) {
        all
    } else {
        Vec::new()
    };
    let at = At {
        claim,
        dir: &dir,
        stack: &stack,
    };

    let mut seen = view.clone();

    if view.as_ref().and_then(url_of).is_some() {
        seen = read_rows(reader, gathered, &at, view.as_ref(), &mut views)
            .ok()?
            .or(seen);
    } else {
        gathered
            .problems
            .push(format!("{}: no URL for PR #{claimed}", claim.repo));
    }
    gathered.views.push((claim.repo.clone(), seen));
    count_pr(gathered, claim, view.as_ref());
    count_peers(gathered, &layers, claim, &mut views);

    if claim
        .branch
        .as_deref()
        .is_some_and(|branch| !branch.is_empty())
        && view.is_none()
    {
        keep_missed_rows(reader, gathered, claim);
    }

    Some(())
}

/// The claimed PR's row, and a row per other layer of its stack.
fn read_rows(
    reader: &Reader<'_>,
    gathered: &mut Gathered,
    at: &At<'_>,
    view: Option<&Value>,
    views: &mut Views<'_>,
) -> Result<Option<Value>, Unserved> {
    let claimed = at.claim.pr.ok_or(Unserved)?;
    let mut left = None;
    let rows: Vec<u64> = if at.stack.is_empty() {
        vec![claimed]
    } else {
        at.stack.to_vec()
    };

    for number in rows {
        let row = if number == claimed {
            view.cloned()
        } else {
            views.of(number)
        };

        if let Some(found) = row.filter(|candidate| url_of(candidate).is_some()) {
            let (row, asked) = pr_link(reader, at, number, &found).ok_or(Unserved)?;

            gathered.links.push(row);

            if number == claimed {
                left = Some(counted(&found, &asked));
            }
        } else {
            gathered
                .problems
                .push(format!("{}: no URL for PR #{number}", at.claim.repo));
        }
    }

    Ok(left)
}

fn count_peers(
    gathered: &mut Gathered,
    layers: &[(String, Option<u64>)],
    claim: &Claim,
    views: &mut Views<'_>,
) {
    let peers: Vec<&(String, Option<u64>)> = layers
        .iter()
        .filter(|(branch, pr)| {
            Some(branch.as_str()) != claim.branch.as_deref() && (pr.is_none() || *pr != claim.pr)
        })
        .collect();

    for (branch, _) in peers.iter().filter(|(_, pr)| pr.is_none()) {
        if !branch_landed(views.reader, views.dir, branch) {
            gathered.stack_unmerged = gathered.stack_unmerged.saturating_add(1);
        }
    }

    for number in peers.iter().filter_map(|(_, pr)| *pr) {
        count_layer(gathered, views.of(number).as_ref());
    }
}

/// A stack layer with its own PR: a ready or unread one means the workspace is not draft-only.
fn count_layer(gathered: &mut Gathered, view: Option<&Value>) {
    let state = view.and_then(|row| text(row, "state"));

    if state != Some("MERGED") {
        gathered.stack_unmerged = gathered.stack_unmerged.saturating_add(1);
    }

    if view.is_none() || (state == Some("OPEN") && !is_draft(view)) {
        gathered.stack_ready = true;
    }

    note_activity(gathered, view);
}

fn is_draft(view: Option<&Value>) -> bool {
    view.and_then(|row| row.get("isDraft"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn note_activity(gathered: &mut Gathered, view: Option<&Value>) {
    if let Some(updated) = view
        .and_then(|row| text(row, "updatedAt"))
        .and_then(date_ms)
    {
        gathered.active_at = Some(gathered.active_at.map_or(updated, |at| at.max(updated)));
    }
}

fn count_pr(gathered: &mut Gathered, claim: &Claim, view: Option<&Value>) {
    let state = view.and_then(|row| text(row, "state"));

    if state == Some("OPEN") {
        gathered.open = gathered.open.saturating_add(1);

        if is_draft(view) {
            gathered.draft = gathered.draft.saturating_add(1);
        }
    } else if state == Some("MERGED") {
        gathered.merged = gathered.merged.saturating_add(1);
    }

    note_activity(gathered, view);
    let head = view
        .filter(|_| {
            claim
                .branch
                .as_deref()
                .is_some_and(|branch| !branch.is_empty())
                && state == Some("MERGED")
        })
        .and_then(|row| text(row, "headRefOid"))
        .filter(|oid| !oid.is_empty());

    if let Some(oid) = head {
        gathered
            .merged_heads
            .retain(|(repo, _)| *repo != claim.repo);
        gathered
            .merged_heads
            .push((claim.repo.clone(), oid.to_owned()));
    }
}

/// The rows the last read had, while they were built for this branch and PR.
fn keep_missed_rows(reader: &Reader<'_>, gathered: &mut Gathered, claim: &Claim) {
    gathered.unread = gathered.unread.saturating_add(1);
    gathered.unread_repos.push(claim.repo.clone());
    let built_for = reader
        .old
        .branches
        .and_then(|branches| branches.get(&claim.repo))
        .and_then(Json::as_str)
        == claim.branch.as_deref();

    if !built_for {
        return;
    }
    let claimed = claim.pr.map(int);

    for link in reader.old.links {
        let Some(info) = link.get("pr") else { continue };

        if info.get("repo").and_then(Json::as_str) != Some(claim.repo.as_str()) {
            continue;
        }
        let same = info.get("number") == claimed.as_ref();
        let in_stack = matches!(info.get("stack"), Some(Json::Arr(layers)) if claimed.as_ref().is_some_and(|number| layers.contains(number)));

        if same || in_stack {
            gathered.kept.push(link.clone());
        }
    }
}

/// Reads every claimed PR of the workspace; none when a reply cannot be printed back as JavaScript does.
pub(crate) fn gather(reader: &Reader<'_>) -> Option<Gathered> {
    let mut gathered = Gathered::default();

    for claim in reader.claims {
        read_claim(reader, &mut gathered, claim)?;
    }

    Some(gathered)
}

/// Each claimed repo's merged PR head through REST, which spends the core budget, not GraphQL's; none unless every claimed PR merged.
pub(crate) fn rest_merged(reader: &Reader<'_>) -> Option<Vec<(String, String)>> {
    let claimed: Vec<&Claim> = reader
        .claims
        .iter()
        .filter(|claim| {
            claim
                .branch
                .as_deref()
                .is_some_and(|branch| !branch.is_empty())
        })
        .collect();

    if claimed.is_empty() || claimed.iter().any(|claim| claim.pr.is_none()) {
        return None;
    }
    let mut heads = Vec::new();

    for claim in claimed {
        let dir = reader.root.join(reader.ws).join(&claim.repo);
        let head = merged_head(reader, &dir, claim.pr?)?;
        let peers: Vec<(String, Option<u64>)> = layers_of(reader, claim)
            .into_iter()
            .filter(|(branch, pr)| {
                Some(branch.as_str()) != claim.branch.as_deref()
                    && (pr.is_none() || *pr != claim.pr)
            })
            .collect();

        if peers
            .iter()
            .any(|(branch, pr)| pr.is_none() && !branch_landed(reader, &dir, branch))
            || peers
                .iter()
                .filter_map(|(_, pr)| *pr)
                .any(|number| merged_head(reader, &dir, number).is_none())
        {
            return None;
        }
        heads.push((claim.repo.clone(), head));
    }

    Some(heads)
}

// Unchecked git spawn: git goes through the injected argv runner that gh uses: time-limited there, not counted
fn branch_landed(reader: &Reader<'_>, dir: &Path, branch: &str) -> bool {
    let run = |words: &[&str]| {
        let cmd: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

        reader
            .gh
            .run_in(&cmd, dir, GH_LIMIT)
            .filter(|done| done.ok)
            .map(|done| done.stdout.trim().to_owned())
    };
    let pulls = run(&["gh", "api", &ob_stacks::head_pulls(branch)])
        .and_then(|reply| serde_json::from_str::<Value>(&reply).ok());
    let tip = run(&[
        "git",
        "for-each-ref",
        "--format=%(objectname)",
        &format!("refs/heads/{branch}"),
    ]);

    pulls.zip(tip).is_some_and(|(pulls, tip)| {
        ob_stacks::landed(&pulls, &tip, |head| {
            run(&["git", "merge-base", "--is-ancestor", &tip, head]).is_some()
        })
    })
}

/// The merged head in a REST PR reply.
fn merged_head(reader: &Reader<'_>, dir: &Path, number: u64) -> Option<String> {
    let cmd: Vec<String> = [
        "gh".to_owned(),
        "api".to_owned(),
        format!("repos/{{owner}}/{{repo}}/pulls/{number}"),
        "--jq".to_owned(),
        "{merged_at, head: .head.sha}".to_owned(),
    ]
    .to_vec();
    let reply: Value = serde_json::from_str(&exec(reader, &cmd, dir)?).ok()?;
    text(&reply, "merged_at").filter(|stamp| !stamp.is_empty())?;
    let head = text(&reply, "head").filter(|oid| !oid.is_empty())?;

    Some(head.to_owned())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::prlist_refresh::Done;
    use crate::testkit_bots::BOTS;

    struct Layer {
        tip: &'static str,
    }

    impl Gh for Layer {
        fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
            let line = cmd.join(" ");
            let (ok, stdout) = if line.contains("pulls?head=") {
                (
                    true,
                    r#"[{"state":"closed","merged_at":"2026-01-01T00:00:00Z","head":{"sha":"abc"}}]"#,
                )
            } else if line.contains("for-each-ref") {
                (true, self.tip)
            } else {
                (false, "")
            };

            Some(Done {
                ok,
                code: Some(i32::from(!ok)),
                stdout: stdout.to_owned(),
                stderr: String::new(),
            })
        }

        fn var(&self, _key: &str) -> Option<String> {
            None
        }

        fn now(&self) -> i64 {
            0
        }
    }

    #[rstest]
    #[case::merged(Some(json!({"state": "MERGED", "isDraft": false})), 0, false)]
    #[case::draft(Some(json!({"state": "OPEN", "isDraft": true})), 1, false)]
    #[case::ready(Some(json!({"state": "OPEN", "isDraft": false})), 1, true)]
    #[case::unread(None, 1, true)]
    fn a_stack_layer_counts_as_ready_only_while_open_and_out_of_draft(
        #[case] view: Option<Value>,
        #[case] unmerged: usize,
        #[case] ready: bool,
    ) {
        let mut gathered = Gathered::default();

        count_layer(&mut gathered, view.as_ref());

        assert_eq!(
            (gathered.stack_unmerged, gathered.stack_ready),
            (unmerged, ready)
        );
    }

    #[rstest]
    #[case::the_merged_head("abc", true)]
    #[case::newer_work("def", false)]
    fn a_layer_with_no_recorded_pr_is_read_by_its_branch(
        #[case] tip: &'static str,
        #[case] want: bool,
    ) {
        let reader = Reader {
            bots: BOTS,
            gh: &Layer { tip },
            meta: Path::new("/root/.overbridge"),
            root: Path::new("/root"),
            ws: "w1",
            claims: &[],
            old: Previous {
                links: &[],
                branches: None,
            },
            shared: Shared::NONE,
            force: false,
        };

        assert_eq!(
            branch_landed(&reader, Path::new("/root/w1/app"), "feat/x"),
            want
        );
    }

    #[test]
    fn the_check_summary_names_failed_statuses_and_leaves_coderabbit_out() {
        let checks = [
            json!({"name": "build", "status": "COMPLETED", "conclusion": "SUCCESS"}),
            json!({"context": "ci/deploy", "state": "ERROR"}),
            json!({"name": "test", "status": "IN_PROGRESS"}),
            json!({"name": "docs", "status": "COMPLETED", "conclusion": "SKIPPED"}),
            json!({"name": "old", "status": "COMPLETED", "conclusion": "STALE"}),
            json!({"context": "CodeRabbit", "state": "FAILURE"}),
        ];
        let got = check_summary(BOTS, &checks, &[], &Usual::new());

        assert_eq!(
            got,
            Some(Json::Obj(vec![
                pair("passed", int(1)),
                pair("pending", int(1)),
                pair(
                    "failing",
                    Json::Arr(vec![Json::Str("ci/deploy".to_owned())])
                ),
                pair(
                    "jobs",
                    Json::Arr(
                        [
                            ("build", "passed"),
                            ("ci/deploy", "failed"),
                            ("test", "running"),
                            ("docs", "skipped"),
                            ("old", "skipped"),
                        ]
                        .map(|(name, state)| Json::Obj(vec![
                            pair("name", Json::Str(name.to_owned())),
                            pair("state", Json::Str(state.to_owned())),
                        ]))
                        .into()
                    )
                ),
            ]))
        );
        assert_eq!(check_summary(BOTS, &checks[5..], &[], &Usual::new()), None);
    }

    struct Tree;

    impl Gh for Tree {
        fn run(&self, cmd: &[String], _limit: Duration) -> Option<Done> {
            let stdout = match cmd.join(" ").as_str() {
                "git ls-tree --name-only abc123 .github/workflows/" => {
                    ".github/workflows/ci.yml\n.github/workflows/README.md\n"
                }
                "git show abc123:.github/workflows/ci.yml" => {
                    "name: CI\njobs:\n  fmt: {}\n  test:\n    needs: fmt\n"
                }
                _ => "",
            };

            Some(Done {
                ok: !stdout.is_empty(),
                code: Some(i32::from(stdout.is_empty())),
                stdout: stdout.to_owned(),
                stderr: String::new(),
            })
        }

        fn var(&self, _key: &str) -> Option<String> {
            None
        }

        fn now(&self) -> i64 {
            0
        }
    }

    #[rstest]
    #[case::from_the_head_commit("abc123", "CI", &["fmt"])]
    #[case::not_an_object_name("--all", "CI", &[])]
    #[case::a_check_no_workflow_runs("abc123", "", &[])]
    fn job_needs_come_from_the_workflow_files_at_the_head(
        #[case] head: &str,
        #[case] workflow: &str,
        #[case] want: &[&str],
    ) {
        let reader = Reader {
            bots: BOTS,
            gh: &Tree,
            meta: Path::new("/root/.overbridge"),
            root: Path::new("/root"),
            ws: "w1",
            claims: &[],
            old: Previous {
                links: &[],
                branches: None,
            },
            shared: Shared::NONE,
            force: false,
        };
        let view = json!({
            "headRefOid": head,
            "statusCheckRollup": [{"name": "test", "workflowName": workflow}],
        });
        let found = workflows_at(&reader, Path::new("/root/w1/app"), &view);
        let needs = job_needs::needs(&found, &[(workflow, "test"), (workflow, "fmt")]);
        let want: Vec<String> = want.iter().map(|&job| job.to_owned()).collect();

        assert_eq!(needs, [want, Vec::new()]);
    }
}
