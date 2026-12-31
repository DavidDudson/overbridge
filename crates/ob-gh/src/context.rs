//! The PR context bundle: what an agent needs to pick up a PR, read once so later reads cost no GitHub call.
//!
//! Pure: query, parser, conflict reader (injected git), freshness rule. `context_store.rs` keeps bundles,
//! `status.rs` reads them.

use ob_prlist::is_rabbit_check;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::checks::{CheckBucket, CheckRow, Context, newest_per_name, row_of, run_ids};
use crate::query::{Parsed, finish, nodes_of, obj_of, str_of};

/// Bundle layout version; a stored bundle of another version reads as none.
pub const CONTEXT_VERSION: u64 = 4;
/// Threads read per PR.
pub const MAX_THREADS: usize = 100;
/// Comments kept per thread.
pub(crate) const MAX_COMMENTS: usize = 50;

/// One comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextComment {
    /// Node id.
    pub id: String,
    /// Login, `ghost` when the account is gone.
    pub author: String,
    /// GitHub's account type is `Bot`.
    pub bot: bool,
    /// The text.
    pub body: String,
    /// When written.
    pub created_at: String,
    /// When last edited.
    pub updated_at: String,
}

/// An unresolved review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextThread {
    /// The id `overbridge pr reply|resolve` takes.
    pub id: String,
    /// File.
    pub path: String,
    /// Line, or the original line when the code moved.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub line: Option<u64>,
    /// The diff no longer has the line.
    pub outdated: bool,
    /// The diff hunk of the first comment.
    pub hunk: String,
    /// Who started it.
    pub author: String,
    /// Whether that was a bot.
    pub bot: bool,
    /// The commit the first comment was made on.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub commit: String,
    /// Its comments, oldest first.
    pub comments: Vec<ContextComment>,
}

/// A submitted review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextReview {
    /// Node id.
    pub id: String,
    /// Login.
    pub author: String,
    /// Bot account.
    pub bot: bool,
    /// `APPROVED`, `CHANGES_REQUESTED`, `COMMENTED`, ...
    pub state: String,
    /// The text.
    pub body: String,
    /// When submitted.
    pub submitted_at: String,
    /// The commit reviewed, empty when GitHub names none.
    #[serde(skip_serializing_if = "String::is_empty", default)]
    pub commit: String,
}

/// A failing check, with its log tail when it could be read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FailingCheck {
    /// Check name.
    pub name: String,
    /// Its state.
    pub state: String,
    /// Where to read it.
    pub link: String,
    /// The last lines of the failing step.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_tail: Option<String>,
    /// Why the log could not be read.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_error: Option<String>,
}

/// A check as `pr status` groups them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextCheck {
    /// Check name.
    pub name: String,
    /// Its bucket.
    pub bucket: CheckBucket,
    /// Where to read it.
    pub link: String,
}

/// A reviewer a review is still asked of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextReviewer {
    /// A user or bot login, or a team's name.
    pub login: String,
    /// Bot account.
    pub bot: bool,
}

/// What a merge of the base into the head would do.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictFacts {
    /// False when the commits are not in the clone, so nothing below was measured.
    pub known: bool,
    /// Commits the base has that the head lacks.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub behind: Option<u64>,
    /// Commits the head has that the base lacks.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ahead: Option<u64>,
    /// A merge would conflict.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub conflicts: Option<bool>,
    /// The files it would conflict in.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub files: Option<Vec<String>>,
    /// Why nothing was measured.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reason: Option<String>,
}

/// A PR's context bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrContext {
    /// Layout version, [`CONTEXT_VERSION`].
    #[serde(rename = "v")]
    pub version: u64,
    /// `owner/name`.
    pub slug: String,
    /// PR number.
    pub pr: u64,
    /// Title.
    pub title: String,
    /// `OPEN`, `CLOSED` or `MERGED`.
    pub state: String,
    /// Web address.
    pub url: String,
    /// Head commit.
    pub head_sha: String,
    /// Base branch.
    pub base_ref: String,
    /// The base commit the conflict facts were measured against.
    pub base_sha: String,
    /// `MERGEABLE`, `CONFLICTING` or `UNKNOWN`.
    pub mergeable: String,
    /// GitHub's merge state.
    pub merge_state_status: String,
    /// `SUCCESS`, `FAILURE`, `PENDING` or `NONE`.
    pub checks: String,
    /// The PR's own `updatedAt`.
    pub updated_at: String,
    /// When this was read (ms since the epoch).
    pub built_at: u64,
    /// Head sha plus the newest thread, comment and review time.
    pub key: String,
    /// Unresolved threads.
    pub threads: Vec<ContextThread>,
    /// Submitted reviews.
    pub reviews: Vec<ContextReview>,
    /// Reviews requested and not yet given.
    pub requested: Vec<ContextReviewer>,
    /// Every check of the last commit.
    pub rows: Vec<ContextCheck>,
    /// The failed checks, with logs.
    pub failing: Vec<FailingCheck>,
    /// Behind, ahead and conflicts.
    pub conflict: ConflictFacts,
    /// What GitHub's page size cut short.
    pub truncated: Vec<String>,
}

/// What the query reads, before the log tails and the conflict facts are added.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawContext {
    /// `owner/name`.
    pub slug: String,
    /// PR number.
    pub pr: u64,
    /// Title.
    pub title: String,
    /// State.
    pub state: String,
    /// Web address.
    pub url: String,
    /// Head commit.
    pub head_sha: String,
    /// Base branch.
    pub base_ref: String,
    /// Base commit.
    pub base_sha: String,
    /// Mergeable.
    pub mergeable: String,
    /// Merge state.
    pub merge_state_status: String,
    /// Rolled-up checks.
    pub checks: String,
    /// The PR's `updatedAt`.
    pub updated_at: String,
    /// Unresolved threads.
    pub threads: Vec<ContextThread>,
    /// Submitted reviews.
    pub reviews: Vec<ContextReview>,
    /// Reviews requested.
    pub requested: Vec<ContextReviewer>,
    /// Checks, with state.
    pub rows: Vec<CheckRow>,
    /// What was cut short.
    pub truncated: Vec<String>,
}

/// The GraphQL query: one call per PR. Resolved threads are read only as a count, so they never cost text.
#[must_use]
pub(crate) fn context_query() -> String {
    format!(
        "query($owner:String!,$name:String!,$pr:Int!){{
repository(owner:$owner,name:$name){{ pullRequest(number:$pr){{
title state url headRefOid baseRefName baseRefOid mergeable mergeStateStatus updatedAt
reviewThreads(first:{MAX_THREADS}){{ pageInfo{{hasNextPage}} nodes{{ id isResolved isOutdated path line originalLine
comments(first:{MAX_COMMENTS}){{ pageInfo{{hasNextPage}} nodes{{ id body createdAt updatedAt diffHunk originalCommit{{oid}} author{{__typename login}} }} }} }} }}
reviews(last:30){{ pageInfo{{hasPreviousPage}} nodes{{ id state body submittedAt commit{{oid}} author{{__typename login}} }} }}
reviewRequests(first:20){{ pageInfo{{hasNextPage}} nodes{{ requestedReviewer{{ __typename ...on User{{login}} ...on Bot{{login}} ...on Team{{name}} }} }} }}
commits(last:1){{ nodes{{ commit{{ statusCheckRollup{{ contexts(first:100){{ pageInfo{{hasNextPage}} nodes{{ __typename ...on CheckRun{{name status conclusion detailsUrl startedAt completedAt}} ...on StatusContext{{context state targetUrl}} }} }} }} }} }} }}
}} }}
rateLimit{{cost remaining resetAt}} }}"
    )
}

fn has_more(value: Option<&Value>, flag: &str) -> bool {
    value
        .and_then(|node| obj_of(node, "pageInfo"))
        .and_then(|part| part.get(flag))
        .and_then(Value::as_bool)
        == Some(true)
}

fn text(value: &Value, key: &str) -> String {
    str_of(value, key).unwrap_or_default().to_owned()
}

fn author_of(node: &Value) -> (String, bool) {
    let arg = obj_of(node, "author");
    let login = arg
        .and_then(|author| str_of(author, "login"))
        .filter(|line| !line.is_empty())
        .unwrap_or("ghost");
    let bot = arg.is_some_and(|author| str_of(author, "__typename") == Some("Bot"));
    (login.to_owned(), bot)
}

fn comment_of(node: &Value) -> ContextComment {
    let (author, bot) = author_of(node);
    ContextComment {
        id: text(node, "id"),
        author,
        bot,
        body: text(node, "body"),
        created_at: text(node, "createdAt"),
        updated_at: text(node, "updatedAt"),
    }
}

fn check_rows(pull: &Value, truncated: &mut Vec<String>) -> Vec<CheckRow> {
    let commit = nodes_of(pull.get("commits"))
        .first()
        .and_then(|node| obj_of(node, "commit"));
    let rollup = commit.and_then(|node| obj_of(node, "statusCheckRollup"));
    let contexts = rollup.and_then(|node| node.get("contexts"));
    if has_more(contexts, "hasNextPage") {
        truncated.push("checks".into());
    }
    let all = nodes_of(contexts)
        .into_iter()
        .map(Context::from_node)
        .collect();
    newest_per_name(all).iter().map(row_of).collect()
}

/// `SUCCESS`, `FAILURE`, `PENDING` or `NONE` for a set of rows.
#[must_use]
pub(crate) fn rollup_of(all_rows: &[CheckRow]) -> &'static str {
    let rows: Vec<&CheckRow> = all_rows
        .iter()
        .filter(|check| !is_rabbit_check(&check.name))
        .collect();
    if rows.is_empty() {
        "NONE"
    } else if rows
        .iter()
        .any(|check| matches!(check.bucket, CheckBucket::Fail | CheckBucket::Cancel))
    {
        "FAILURE"
    } else if rows
        .iter()
        .any(|check| check.bucket == CheckBucket::Pending)
    {
        "PENDING"
    } else {
        "SUCCESS"
    }
}

/// The cache key: head sha, then the newest thread, comment and review time.
#[must_use]
pub(crate) fn context_key_of(
    head_sha: &str,
    threads: &[ContextThread],
    reviews: &[ContextReview],
) -> String {
    let newest = threads
        .iter()
        .flat_map(|text| text.comments.iter().map(|check| check.updated_at.as_str()))
        .chain(reviews.iter().map(|review| review.submitted_at.as_str()))
        .fold("", |arg, byte| if arg > byte { arg } else { byte });
    format!("{head_sha}:{newest}")
}

fn thread_of(thread: &Value, truncated: &mut Vec<String>) -> Option<ContextThread> {
    if thread.get("isResolved").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if has_more(thread.get("comments"), "hasNextPage")
        && !truncated.iter().any(|text| text == "comments")
    {
        truncated.push("comments".into());
    }
    let comments = nodes_of(thread.get("comments"));
    let first = comments.first().copied();
    let (author, bot) = first.map_or_else(|| ("ghost".to_owned(), false), author_of);
    let line = thread
        .get("line")
        .and_then(Value::as_u64)
        .or_else(|| thread.get("originalLine").and_then(Value::as_u64));
    Some(ContextThread {
        id: text(thread, "id"),
        path: text(thread, "path"),
        line,
        outdated: thread.get("isOutdated").and_then(Value::as_bool) == Some(true),
        hunk: first.map_or_default(|field| text(field, "diffHunk")),
        author,
        bot,
        commit: first
            .and_then(|comment| obj_of(comment, "originalCommit"))
            .map_or_default(|commit| text(commit, "oid")),
        comments: comments.into_iter().map(comment_of).collect(),
    })
}

fn review_of(row: &Value) -> Option<ContextReview> {
    let state = text(row, "state");
    // a pending review is the user's own unsent draft
    if state == "PENDING" {
        return None;
    }
    let (author, bot) = author_of(row);
    Some(ContextReview {
        id: text(row, "id"),
        author,
        bot,
        state,
        body: text(row, "body"),
        submitted_at: text(row, "submittedAt"),
        commit: row
            .pointer("/commit/oid")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

fn reviewer_of(number: &Value) -> Option<ContextReviewer> {
    let who = obj_of(number, "requestedReviewer")?;
    let login = str_of(who, "login").or_else(|| str_of(who, "name"))?;
    (!login.is_empty()).then(|| ContextReviewer {
        login: login.to_owned(),
        bot: str_of(who, "__typename") == Some("Bot"),
    })
}

/// One reply of `context_query`; a missing PR is an error, so never cached as empty.
///
/// # Errors
/// GitHub's own message, or that it has no such PR.
pub fn parse_context(reply: &Value, slug: &str, pr: u64) -> Result<Parsed<RawContext>, String> {
    let data = obj_of(reply, "data");
    let pull = data
        .and_then(|data| obj_of(data, "repository"))
        .and_then(|node| obj_of(node, "pullRequest"));
    let (Some(data), Some(pull)) = (data, pull) else {
        let message = reply
            .get("errors")
            .and_then(Value::as_array)
            .and_then(|error| error.iter().find(|error| error.is_object()))
            .and_then(|error| str_of(error, "message"))
            .filter(|matched| !matched.is_empty());
        return Err(message.map_or_else(|| format!("GitHub has no PR {slug}#{pr}"), str::to_owned));
    };
    let mut truncated: Vec<String> = Vec::new();
    if has_more(pull.get("reviewThreads"), "hasNextPage") {
        truncated.push("threads".into());
    }
    if has_more(pull.get("reviews"), "hasPreviousPage") {
        truncated.push("reviews".into());
    }
    let threads = nodes_of(pull.get("reviewThreads"))
        .into_iter()
        .filter_map(|text| thread_of(text, &mut truncated))
        .collect();
    let reviews = nodes_of(pull.get("reviews"))
        .into_iter()
        .filter_map(review_of)
        .collect();
    let requested = nodes_of(pull.get("reviewRequests"))
        .into_iter()
        .filter_map(reviewer_of)
        .collect();
    let rows = check_rows(pull, &mut truncated);
    let value = RawContext {
        slug: slug.to_owned(),
        pr,
        title: text(pull, "title"),
        state: text(pull, "state"),
        url: text(pull, "url"),
        head_sha: text(pull, "headRefOid"),
        base_ref: text(pull, "baseRefName"),
        base_sha: text(pull, "baseRefOid"),
        mergeable: text(pull, "mergeable"),
        merge_state_status: text(pull, "mergeStateStatus"),
        checks: rollup_of(&rows).to_owned(),
        updated_at: text(pull, "updatedAt"),
        threads,
        reviews,
        requested,
        rows,
        truncated,
    };
    Ok(finish(value, data))
}

/// The failing rows (a cancelled run counts).
#[must_use]
pub(crate) fn failing_rows(rows: &[CheckRow]) -> Vec<&CheckRow> {
    rows.iter()
        .filter(|check| matches!(check.bucket, CheckBucket::Fail | CheckBucket::Cancel))
        .collect()
}

/// Where a check's log is: one job, or a whole run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LogTarget {
    /// An Actions job id.
    Job(String),
    /// An Actions run id.
    Run(String),
}

/// The run or job of a check, when its link is an Actions page.
#[must_use]
pub(crate) fn log_target_of(link: &str) -> Option<LogTarget> {
    run_ids(link).map(|ids| match ids.job {
        Some(job) => LogTarget::Job(job),
        None => LogTarget::Run(ids.run),
    })
}

/// The output of one git run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitResult {
    /// Exit code 0.
    pub ok: bool,
    /// What it printed.
    pub stdout: String,
}

/// Runs git in the server's clone of one repo.
pub trait Git {
    /// Run `git <args>`.
    fn run(&self, args: &[&str]) -> impl Future<Output = GitResult> + Send;
}

fn is_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn unknown(reason: String) -> ConflictFacts {
    ConflictFacts {
        known: false,
        reason: Some(reason),
        ..ConflictFacts::default()
    }
}

/// Behind/ahead of the base and the files a base merge would conflict in, by commit id on the clone's objects.
///
/// No ref need be current and no worktree is touched; commits missing from the clone say so.
pub async fn conflict_of<Gql: Git + Sync>(
    git: &Gql,
    base_sha: &str,
    head_sha: &str,
) -> ConflictFacts {
    if !is_sha(base_sha) || !is_sha(head_sha) {
        return unknown("GitHub gave no commit ids".into());
    }
    for sha in [base_sha, head_sha] {
        if !git
            .run(&["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .await
            .ok
        {
            return unknown(format!(
                "commit {} is not in the server's clone yet",
                sha.chars().take(8).collect::<String>()
            ));
        }
    }
    let counts = git
        .run(&[
            "rev-list",
            "--left-right",
            "--count",
            &format!("{base_sha}...{head_sha}"),
        ])
        .await;
    let mut nums = counts.stdout.split_whitespace().map(str::parse::<u64>);
    let (Some(Ok(behind)), Some(Ok(ahead)), true) = (nums.next(), nums.next(), counts.ok) else {
        return unknown("git rev-list failed".into());
    };
    let merged = git
        .run(&[
            "merge-tree",
            "--write-tree",
            "--name-only",
            "--no-messages",
            base_sha,
            head_sha,
        ])
        .await;
    if merged.ok {
        return ConflictFacts {
            known: true,
            behind: Some(behind),
            ahead: Some(ahead),
            conflicts: Some(false),
            files: Some(Vec::new()),
            reason: None,
        };
    }
    // exit 1 is a conflicted merge; the first line is the tree, the rest the conflicted files
    let files: Vec<String> = merged
        .stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .skip(1)
        .map(str::to_owned)
        .collect();
    if files.is_empty() {
        return ConflictFacts {
            known: false,
            behind: Some(behind),
            ahead: Some(ahead),
            reason: Some("git merge-tree failed".into()),
            ..ConflictFacts::default()
        };
    }
    ConflictFacts {
        known: true,
        behind: Some(behind),
        ahead: Some(ahead),
        conflicts: Some(true),
        files: Some(files),
        reason: None,
    }
}

/// What the shared item store knows of a PR, cheap and already current for a claimed one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextProbe {
    /// When the store last read the PR.
    pub at: Option<u64>,
    /// Head commit.
    pub head_sha: Option<String>,
    /// The PR's `updatedAt`.
    pub updated_at: Option<String>,
    /// Rolled-up checks.
    pub checks: Option<String>,
    /// Merge state.
    pub merge_state_status: Option<String>,
    /// Merged or closed: nothing about it changes any more.
    pub immutable: bool,
}

/// How long a bundle is served when the store knows nothing of the PR to compare with.
pub(crate) const UNPROBED_TTL_MS: u64 = 120_000;

const fn older(at: u64, now: u64, max: u64) -> bool {
    now.saturating_sub(at) > max || at.saturating_sub(now) > max
}

/// Whether `bundle` still answers (`dirty`: a write the server knows of since the read).
///
/// A write drops it; a finished PR never expires. Otherwise served for `UNPROBED_TTL_MS`, past that only while
/// the store, having looked at the PR since the read, sees the same head, update time and check state.
#[must_use]
pub fn is_fresh(bundle: &PrContext, probe: Option<&ContextProbe>, dirty: bool, now: u64) -> bool {
    if dirty {
        return false;
    }
    if bundle.state != "OPEN" && probe.is_none_or(|part| part.immutable) {
        return true;
    }
    if !older(bundle.built_at, now, UNPROBED_TTL_MS) {
        return true;
    }
    let Some(part) = probe else { return false };
    let (Some(at), Some(head), Some(updated)) = (part.at, &part.head_sha, &part.updated_at) else {
        return false;
    };
    at > bundle.built_at
        && *head == bundle.head_sha
        && *updated == bundle.updated_at
        && part
            .checks
            .as_ref()
            .is_none_or(|check| *check == bundle.checks)
        && part
            .merge_state_status
            .as_ref()
            .is_none_or(|matched| *matched == bundle.merge_state_status)
}
