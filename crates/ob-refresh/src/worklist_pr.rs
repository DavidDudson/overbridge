//! Who holds each work row and where its pull request stands, read after the boards. A row that cannot be read keeps
//! what the board said.

use std::collections::HashMap;

use ob_prlist::{Bots, CheckFact, CheckOutcome};
use ob_proto::gui::{ReviewerState, WorkChecks, WorkComment, WorkPr, WorkPrState, WorkReviewer};
use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_detail::{self, Pick};
use crate::worklist_merged;
use crate::worklist_waits::{BLOCKING, Walk};

/// Issues asked for in one query.
pub(crate) const BATCH: usize = 25;

/// Most characters kept of a review comment.
const BODY_CHARS: usize = 300;

pub(crate) const PAGE: usize = 100;

pub(crate) const MAX_PAGES: usize = 50;

const SEARCH_BATCH: usize = 10;

const BAD_SHAPE: &str = "unexpected reply shape";

pub(crate) const LIGHT_FIELDS: &str =
    "number url state updatedAt title headRefName isCrossRepository";

const PR_FIELDS: &str = "number url title state isDraft updatedAt mergeable headRefName isCrossRepository author{login} commits(last:1){nodes{commit{statusCheckRollup{state contexts(first:100){nodes{__typename ...on CheckRun{name status conclusion} ...on StatusContext{context state}}}}}}} reviewRequests(first:20){nodes{requestedReviewer{__typename ...on User{login} ...on Team{name}}}} latestOpinionatedReviews(first:20){nodes{author{__typename login} state submittedAt}} latestReviews(first:20){nodes{author{__typename login} state submittedAt}} reviewThreads(last:20){nodes{isResolved path line comments(first:1){nodes{author{login} body}}}}";

/// Sets `owner` and `pr` on the rows of GitHub issues of `slug`, whose `id` is the issue number. A pull request is
/// linked when it closes the issue.
///
/// # Errors
///
/// Returns why a query could not be read.
pub(crate) fn add_issue_facts(
    ctx: &Ctx<'_>,
    slug: &str,
    rows: &mut [Value],
    walk: &mut Walk,
) -> Result<(), String> {
    let mut failure = None;
    let mut picks: HashMap<u64, Pick> = HashMap::new();

    for batch in rows.chunks_mut(BATCH) {
        let asked: String = batch
            .iter()
            .filter_map(number_of)
            .map(|number| format!("i{number}:issue(number:{number}){{...I}} "))
            .collect::<Vec<_>>()
            .concat();

        if asked.is_empty() {
            continue;
        }
        let read = repository_of(
            ctx,
            slug,
            "PRs",
            &format!(
                "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{asked}}}}} fragment I on Issue{{assignees(first:1){{nodes{{login}}}} blockedBy(first:20){{nodes{{number state}}}} {BLOCKING} closedByPullRequestsReferences(first:5,includeClosedPrs:true){{nodes{{{LIGHT_FIELDS} repository{{nameWithOwner}}}}}}}}"
            ),
        );
        let repository = match read {
            Ok(repository) => repository,
            Err(why) => {
                failure = Some(why);
                continue;
            }
        };

        for row in batch {
            let Some(number) = number_of(row) else {
                continue;
            };
            let Some(issue) = repository.get(format!("i{number}")) else {
                continue;
            };
            let owner = text(issue, "/assignees/nodes/0/login");
            let closing = nodes(issue, "/closedByPullRequestsReferences/nodes");

            if let Some(pr) = best_of(closing, |pr| pr) {
                let of = text(pr, "/repository/nameWithOwner").unwrap_or_else(|| slug.to_owned());

                picks.insert(number, (of, pr.clone()));
            }
            set(row, owner, None);
            set_blockers(row, issue);
            walk.take(&text(row, "/url").unwrap_or_default(), issue);
        }
    }
    let (details, unread) = worklist_detail::read(ctx, picks.values())?;

    for row in rows {
        let pr = number_of(row)
            .and_then(|number| worklist_detail::id_of(picks.get(&number)?))
            .and_then(|id| details.get(&id))
            .and_then(|pr| pr_of(ctx.bots, pr));

        set(row, None, pr);
    }

    unread.or(failure).map_or(Ok(()), Err)
}

/// Sets `pr` on Jira rows from the pull requests of `slugs` that name the ticket in their branch or title.
///
/// # Errors
///
/// Returns why a repo could not be read; the other repos are still applied.
pub(crate) fn add_key_facts(
    ctx: &Ctx<'_>,
    slugs: &[String],
    rows: &mut [Value],
) -> Result<(), String> {
    if rows.is_empty() {
        return Ok(());
    }
    let mut found = Vec::new();
    let mut listed = Vec::new();
    let mut recent = Vec::new();
    let mut failure = None;

    for slug in slugs {
        match list_pulls(ctx, slug) {
            Ok((pulls, merged)) => {
                found.extend(pulls);
                listed.push(slug.as_str());
                recent.push((slug.as_str(), merged));
            }
            Err(why) if rate_limited(&why) => return Err(why),
            Err(why) => failure = Some(why),
        }
    }
    let repo_unread = failure.is_some();
    let unmatched: Vec<&str> = rows
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str))
        .filter(|key| picked(&found, key).is_none())
        .collect();

    let (pulls, unsearched) = search_merged(ctx, &listed, &unmatched);

    found.extend(pulls);

    match unsearched {
        Some(why) if rate_limited(&why) => return Err(why),
        Some(why) => failure = Some(why),
        None => {}
    }
    if let Err(why) = add_older(ctx, rows, &recent, &mut found) {
        if rate_limited(&why) {
            return Err(why);
        }
        failure = Some(why);
    }
    let picks: Vec<Option<Pick>> = rows
        .iter()
        .map(|row| picked(&found, row.get("id")?.as_str()?))
        .collect();
    let (details, unread) = worklist_detail::read(ctx, picks.iter().flatten())?;
    failure = unread.or(failure);

    for (row, pick) in rows.iter_mut().zip(picks) {
        let pr = pick
            .and_then(|pick| details.get(&worklist_detail::id_of(&pick)?))
            .and_then(|pr| pr_of(ctx.bots, pr))
            .filter(|pr| !(repo_unread && pr.state == WorkPrState::Merged));

        set(row, None, pr);
    }

    failure.map_or(Ok(()), Err)
}

fn add_older(
    ctx: &Ctx<'_>,
    rows: &[Value],
    recent: &[(&str, Value)],
    found: &mut Vec<Found>,
) -> Result<(), String> {
    let unfound = rows
        .iter()
        .filter_map(|row| row.get("id").and_then(Value::as_str))
        .any(|key| picked(found, key).is_none());

    if !unfound {
        return Ok(());
    }
    let mut failure = None;

    for (slug, merged) in recent {
        let (pulls, unread) = worklist_merged::prefixed(ctx, slug, merged);

        found.extend(pulls.into_iter().map(|pr| Found {
            slug: (*slug).to_owned(),
            pr,
        }));

        match unread {
            Some(why) if rate_limited(&why) => return Err(why),
            Some(why) => failure = Some(why),
            None => {}
        }
    }

    failure.map_or(Ok(()), Err)
}

struct Found {
    slug: String,
    pr: Value,
}

fn picked(found: &[Found], key: &str) -> Option<Pick> {
    // a fork's PR can name any ticket, so it is not the ticket's work
    let named = found.iter().filter(|found| {
        found.pr.get("isCrossRepository") != Some(&Value::Bool(true))
            && ["/headRefName", "/title"]
                .iter()
                .any(|path| names(&text(&found.pr, path).unwrap_or_default(), key))
    });
    let best = best_of(named, |found| &found.pr)?;

    Some((best.slug.clone(), best.pr.clone()))
}

fn list_pulls(ctx: &Ctx<'_>, slug: &str) -> Result<(Vec<Found>, Value), String> {
    let mut found = Vec::new();
    let mut recent = Value::Null;
    let mut after: Option<String> = None;

    for page in 0..MAX_PAGES {
        let cursor = after.map_or_else(String::new, |cursor| {
            format!(",after:{}", Value::String(cursor))
        });
        let merged = if page == 0 {
            format!(" {}", worklist_merged::merged_connection("merged", ""))
        } else {
            String::new()
        };
        let repository = repository_of(
            ctx,
            slug,
            "PRs",
            &format!(
                "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{open:pullRequests(states:OPEN,first:{PAGE},orderBy:{{field:CREATED_AT,direction:DESC}}{cursor}){{pageInfo{{hasNextPage endCursor}} nodes{{{LIGHT_FIELDS}}}}}{merged}}}}}"
            ),
        )?;
        let pulls = nodes(&repository, "/open/nodes").chain(nodes(&repository, "/merged/nodes"));

        found.extend(pulls.map(|pr| Found {
            slug: slug.to_owned(),
            pr: pr.clone(),
        }));

        if let Some(merged) = repository.get("merged") {
            recent = merged.clone();
        }
        let more = repository.pointer("/open/pageInfo/hasNextPage") == Some(&Value::Bool(true));

        after = text(&repository, "/open/pageInfo/endCursor").filter(|_| more);

        if after.is_none() {
            break;
        }
    }

    Ok((found, recent))
}

fn search_merged(ctx: &Ctx<'_>, slugs: &[&str], keys: &[&str]) -> (Vec<Found>, Option<String>) {
    let mut found = Vec::new();
    let mut failure = None;

    if slugs.is_empty() {
        return (found, failure);
    }
    let repos = slugs
        .iter()
        .map(|slug| format!("repo:{slug}"))
        .collect::<Vec<_>>()
        .join(" ");

    for batch in keys.chunks(SEARCH_BATCH) {
        let asked = batch
            .iter()
            .flat_map(|key| [format!("head:{key}"), format!("\"{key}\" in:title,body")])
            .enumerate()
            .map(|(index, term)| {
                let search = Value::String(format!(
                    "{repos} is:pr is:merged sort:updated-desc {term}"
                ));

                format!(
                    "s{index}:search(type:ISSUE,first:{PAGE},query:{search}){{nodes{{...on PullRequest{{{LIGHT_FIELDS} repository{{nameWithOwner}}}}}}}} "
                )
            })
            .collect::<Vec<_>>()
            .concat();
        let data = match graphql(ctx, &format!("query{{{asked}}}"), &[]) {
            Ok(data) => data,
            Err(why) => {
                let stop = rate_limited(&why);

                failure = Some(format!(
                    "searching the merged PRs of {} failed: {why}",
                    slugs.join(", ")
                ));

                if stop {
                    break;
                }

                continue;
            }
        };

        for search in data.as_object().into_iter().flat_map(|data| data.values()) {
            found.extend(nodes(search, "/nodes").filter_map(|pr| {
                Some(Found {
                    slug: text(pr, "/repository/nameWithOwner")
                        .and_then(|name| slugs.iter().find(|slug| slug.eq_ignore_ascii_case(&name)))
                        .map(|slug| (*slug).to_owned())?,
                    pr: pr.clone(),
                })
            }));
        }
    }

    (found, failure)
}

pub(crate) fn read_pulls(
    ctx: &Ctx<'_>,
    slug: &str,
    numbers: &[u64],
) -> Result<Vec<(u64, Value)>, String> {
    let asked = numbers
        .iter()
        .map(|number| format!("p{number}:pullRequest(number:{number}){{{PR_FIELDS}}} "))
        .collect::<Vec<_>>()
        .concat();
    let repository = repository_of(
        ctx,
        slug,
        "PRs",
        &format!(
            "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{asked}}}}}"
        ),
    )?;

    Ok(numbers
        .iter()
        .filter_map(|number| Some((*number, repository.get(format!("p{number}"))?.clone())))
        .collect())
}

pub(crate) fn rate_limited(why: &str) -> bool {
    let why = why.to_ascii_lowercase();

    ["rate limit", "rate_limited", "abuse detection"]
        .iter()
        .any(|mark| why.contains(mark))
}

/// The open issues blocking a row the board read none for: a project board reads no blockers.
fn set_blockers(row: &mut Value, issue: &Value) {
    let open: Vec<Value> = nodes(issue, "/blockedBy/nodes")
        .filter(|blocker| text(blocker, "/state").as_deref() == Some("OPEN"))
        .filter_map(|blocker| blocker.get("number").and_then(Value::as_u64))
        .map(|number| Value::String(number.to_string()))
        .collect();
    let none = row
        .get("blockedBy")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);

    if none
        && !open.is_empty()
        && let Some(fields) = row.as_object_mut()
    {
        fields.insert("blockedBy".to_owned(), Value::Array(open));
    }
}

pub(crate) fn repository_of(
    ctx: &Ctx<'_>,
    slug: &str,
    what: &str,
    query: &str,
) -> Result<Value, String> {
    let (owner, name) = slug.split_once('/').unwrap_or((slug, ""));
    let failed = |why: &str| format!("reading the {what} of {slug} failed: {why}");

    graphql(ctx, query, &[("owner", owner), ("name", name)])
        .map_err(|why| failed(&why))?
        .get_mut("repository")
        .map(Value::take)
        .filter(Value::is_object)
        .ok_or_else(|| failed(BAD_SHAPE))
}

fn graphql(ctx: &Ctx<'_>, query: &str, vars: &[(&str, &str)]) -> Result<Value, String> {
    let mut cmd = ["gh", "api", "graphql", "-f", &format!("query={query}")]
        .map(str::to_owned)
        .to_vec();

    for (name, value) in vars {
        cmd.extend(["-F".to_owned(), format!("{name}={value}")]);
    }
    let out = ctx.runner.run(&cmd);

    if !out.ok {
        let why = if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };

        return Err(why.lines().next().unwrap_or("").to_owned());
    }
    serde_json::from_str::<Value>(&out.stdout)
        .ok()
        .and_then(|mut reply| reply.get_mut("data").map(Value::take))
        .filter(Value::is_object)
        .ok_or_else(|| BAD_SHAPE.to_owned())
}

fn number_of(row: &Value) -> Option<u64> {
    row.get("id")?.as_str()?.parse().ok()
}

fn set(row: &mut Value, owner: Option<String>, pr: Option<WorkPr>) {
    let Some(row) = row.as_object_mut() else {
        return;
    };

    if let Some(owner) = owner {
        row.insert("owner".to_owned(), json!(owner));
    }

    if let Some(pr) = pr {
        row.insert("pr".to_owned(), json!(pr));
    }
}

pub(crate) fn text(value: &Value, path: &str) -> Option<String> {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

pub(crate) fn nodes<'a>(value: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    value
        .pointer(path)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// Whether `text` holds the ticket `key` on its own, in any case: `ENG-1` is not in `ENG-12`.
fn names(text: &str, key: &str) -> bool {
    let text = text.to_ascii_uppercase();
    let key = key.to_ascii_uppercase();

    text.match_indices(&key).any(|(start, _)| {
        let before = text.get(..start).and_then(|head| head.chars().next_back());
        let after = text
            .get(start.saturating_add(key.len())..)
            .and_then(|tail| tail.chars().next());

        !before.is_some_and(|ch| ch.is_ascii_alphanumeric())
            && !after.is_some_and(|ch| ch.is_ascii_alphanumeric())
    })
}

/// The pull request to show: an open one over a merged one, then the latest updated. A closed unmerged one is none.
#[cfg(test)]
fn pick<'a>(prs: impl Iterator<Item = &'a Value>) -> Option<WorkPr> {
    best_of(prs, |pr| pr).and_then(|pr| pr_of(crate::testkit_bots::BOTS, pr))
}

fn best_of<T>(items: impl Iterator<Item = T>, pr: impl Fn(&T) -> &Value) -> Option<T> {
    items
        .filter(|item| matches!(text(pr(item), "/state").as_deref(), Some("OPEN" | "MERGED")))
        .max_by_key(|item| {
            (
                text(pr(item), "/state").as_deref() == Some("OPEN"),
                text(pr(item), "/updatedAt"),
            )
        })
}

fn pr_of(bots: Bots, pr: &Value) -> Option<WorkPr> {
    // a detail read can find a PR closed since the light one picked it
    let state = match text(pr, "/state").as_deref() {
        Some("MERGED") => WorkPrState::Merged,
        Some("OPEN") if pr.get("isDraft") == Some(&Value::Bool(true)) => WorkPrState::Draft,
        Some("OPEN") => WorkPrState::Open,
        _ => return None,
    };

    Some(WorkPr {
        number: pr.get("number")?.as_u64()?,
        url: text(pr, "/url")?,
        state,
        checks: checks_of(bots, pr),
        conflict: state != WorkPrState::Merged
            && text(pr, "/mergeable").as_deref() == Some("CONFLICTING"),
        reviewers: reviewers_of(pr),
        unresolved: unresolved_of(pr),
    })
}

fn checks_of(bots: Bots, pr: &Value) -> Option<WorkChecks> {
    const ROLLUP: &str = "/commits/nodes/0/commit/statusCheckRollup";
    let contexts: Vec<(String, CheckOutcome)> = nodes(pr, &format!("{ROLLUP}/contexts/nodes"))
        .filter_map(|check| {
            let status = text(check, "/status");
            let state = text(check, "/conclusion").or_else(|| text(check, "/state"));
            let outcome = if status.is_some_and(|status| status != "COMPLETED")
                || matches!(state.as_deref(), Some("PENDING" | "EXPECTED"))
            {
                CheckOutcome::Running
            } else if matches!(
                state.as_deref(),
                Some(
                    "FAILURE"
                        | "ERROR"
                        | "TIMED_OUT"
                        | "CANCELLED"
                        | "ACTION_REQUIRED"
                        | "STARTUP_FAILURE"
                )
            ) {
                CheckOutcome::Failed
            } else {
                CheckOutcome::Passed
            };

            Some((
                text(check, "/name").or_else(|| text(check, "/context"))?,
                outcome,
            ))
        })
        .collect();
    let facts: Vec<CheckFact<'_>> = contexts
        .iter()
        .map(|(name, outcome)| CheckFact {
            name,
            outcome: *outcome,
        })
        .collect();

    match bots.ci_rollup(text(pr, &format!("{ROLLUP}/state")).as_deref(), &facts) {
        "success" => Some(WorkChecks::Success),
        "failure" => Some(WorkChecks::Failure),
        "pending" => Some(WorkChecks::Pending),
        _ => None,
    }
}

/// The login of a review's author, unless a bot or the pull request's own author.
fn person(review: &Value, author: Option<&str>) -> Option<String> {
    if text(review, "/author/__typename").as_deref() == Some("Bot") {
        return None;
    }

    text(review, "/author/login").filter(|login| Some(login.as_str()) != author)
}

fn reviewers_of(pr: &Value) -> Vec<WorkReviewer> {
    let author = text(pr, "/author/login");
    let mut reviewers: Vec<WorkReviewer> = Vec::new();

    for path in ["/latestOpinionatedReviews/nodes", "/latestReviews/nodes"] {
        for review in nodes(pr, path) {
            let state = match text(review, "/state").as_deref() {
                Some("APPROVED") => ReviewerState::Approved,
                Some("CHANGES_REQUESTED") => ReviewerState::Changes,
                Some("DISMISSED") => ReviewerState::Reapprove,
                Some("COMMENTED") => ReviewerState::Commented,
                _ => continue,
            };
            let Some(login) = person(review, author.as_deref()) else {
                continue;
            };

            if reviewers.iter().all(|seen| seen.login != login) {
                reviewers.push(WorkReviewer {
                    login,
                    state,
                    at: text(review, "/submittedAt"),
                });
            }
        }
    }

    for request in nodes(pr, "/reviewRequests/nodes") {
        let Some(login) = text(request, "/requestedReviewer/login")
            .or_else(|| text(request, "/requestedReviewer/name"))
        else {
            continue;
        };

        match reviewers.iter_mut().find(|seen| seen.login == login) {
            Some(seen) if seen.state == ReviewerState::Approved => {
                seen.state = ReviewerState::Reapprove;
            }
            Some(seen) if seen.state == ReviewerState::Reapprove => {}
            Some(seen) => seen.state = ReviewerState::Requested,
            None => reviewers.push(WorkReviewer {
                login,
                state: ReviewerState::Requested,
                at: None,
            }),
        }
    }

    reviewers
}

fn unresolved_of(pr: &Value) -> Vec<WorkComment> {
    nodes(pr, "/reviewThreads/nodes")
        .filter(|thread| thread.get("isResolved") == Some(&Value::Bool(false)))
        .filter_map(|thread| {
            let body = text(thread, "/comments/nodes/0/body")?;

            Some(WorkComment {
                author: text(thread, "/comments/nodes/0/author/login").unwrap_or_default(),
                path: text(thread, "/path").unwrap_or_default(),
                line: thread.get("line").and_then(Value::as_u64),
                body: body.chars().take(BODY_CHARS).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::worklist_board::{Out, Runner};
    use crate::worklist_values::Values;

    /// Answers for the repo `acme/app` only.
    struct OneRepo(&'static str);

    impl Runner for OneRepo {
        fn run(&self, cmd: &[String]) -> Out {
            let ok = cmd
                .iter()
                .any(|arg| arg == "name=app" || arg.starts_with("query=query{s0:search"));

            Out {
                ok,
                stdout: if ok { self.0.to_owned() } else { String::new() },
                stderr: if ok {
                    String::new()
                } else {
                    "HTTP 502\nmore".to_owned()
                },
            }
        }
    }

    struct Script {
        replies: Vec<(&'static str, Result<String, &'static str>)>,
        asked: std::cell::RefCell<Vec<String>>,
    }

    impl Script {
        fn new(replies: Vec<(&'static str, Result<String, &'static str>)>) -> Self {
            Self {
                replies,
                asked: std::cell::RefCell::default(),
            }
        }
    }

    impl Runner for Script {
        fn run(&self, cmd: &[String]) -> Out {
            let line = cmd.join(" ");
            let reply = self
                .replies
                .iter()
                .find(|(marker, _)| line.contains(marker))
                .map_or_else(
                    || Ok(r#"{"data":{"repository":{}}}"#.to_owned()),
                    |(_, reply)| reply.clone(),
                );

            self.asked.borrow_mut().push(line);

            match reply {
                Ok(stdout) => Out {
                    ok: true,
                    stdout,
                    stderr: String::new(),
                },
                Err(why) => Out {
                    ok: false,
                    stdout: String::new(),
                    stderr: why.to_owned(),
                },
            }
        }
    }

    fn light(number: u64, state: &str, branch: &str) -> Value {
        json!({ "number": number, "url": "u", "state": state, "headRefName": branch,
            "repository": { "nameWithOwner": "acme/app" } })
    }

    fn repository(body: &Value) -> String {
        json!({ "data": { "repository": body } }).to_string()
    }

    fn linked(runner: &Script, keys: &[&str]) -> (Result<(), String>, Vec<Option<u64>>) {
        linked_in(tempfile::tempdir().unwrap().path(), runner, keys)
    }

    fn linked_in(
        meta: &std::path::Path,
        runner: &Script,
        keys: &[&str],
    ) -> (Result<(), String>, Vec<Option<u64>>) {
        let values = Values::new(meta);
        let vars = |_: &str| None;
        let now = || 1_000;
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner,
            values: &values,
            vars: &vars,
            now: &now,
        };
        let mut rows: Vec<Value> = keys.iter().map(|key| json!({ "id": key })).collect();
        let read = add_key_facts(&ctx, &["acme/app".to_owned()], &mut rows);
        let numbers = rows
            .iter()
            .map(|row| row.pointer("/pr/number").and_then(Value::as_u64))
            .collect();

        (read, numbers)
    }

    #[test]
    fn open_prs_are_paged_and_merged_ones_found_recent_or_old() {
        let runner = Script::new(vec![
            (
                "p1:pullRequest",
                Ok(repository(&json!({
                    "p1": light(1, "OPEN", "ENG-1"),
                    "p3": light(3, "MERGED", "ENG-2"),
                    "p4": light(4, "MERGED", "ENG-3"),
                }))),
            ),
            (
                r#"after:"next""#,
                Ok(repository(
                    &json!({ "open": { "nodes": [light(1, "OPEN", "ENG-1-late")] } }),
                )),
            ),
            (
                "states:OPEN",
                Ok(repository(&json!({
                    "open": { "pageInfo": { "hasNextPage": true, "endCursor": "next" }, "nodes": [] },
                    "merged": { "nodes": [light(2, "MERGED", "ENG-1"), light(3, "MERGED", "ENG-2")] },
                }))),
            ),
            (
                "search(",
                Ok(
                    json!({ "data": { "s0": { "nodes": [light(4, "MERGED", "ENG-3-old")] } } })
                        .to_string(),
                ),
            ),
        ]);
        let found = linked(&runner, &["ENG-1", "ENG-2", "ENG-3"]);

        assert_eq!(found, (Ok(()), vec![Some(1), Some(3), Some(4)]));

        let searched = runner.asked.borrow().iter().any(|line| {
            line.contains("head:ENG-3")
                && !line.contains("head:ENG-1")
                && !line.contains("head:ENG-2")
        });

        assert!(searched);
    }

    #[test]
    fn an_old_prefixed_branch_is_found_by_paging_once() {
        let merged = |number, branch: &str, at: &str| {
            let mut pr = light(number, "MERGED", branch);

            pr["updatedAt"] = json!(at);
            pr
        };
        let replies = || {
            vec![
                (
                    "p7:pullRequest",
                    Ok(repository(&json!({ "p7": light(7, "MERGED", "x") }))),
                ),
                (
                    r#"after:"c1""#,
                    Ok(repository(&json!({ "older": { "nodes": [
                        merged(7, "feature/ENG-3-fix", "2026-01-01T00:00:00Z")
                    ] } }))),
                ),
                (
                    "states:OPEN",
                    Ok(repository(&json!({ "merged": {
                        "pageInfo": { "hasNextPage": true, "endCursor": "c1" },
                        "nodes": [merged(9, "main-fix", "2026-02-01T00:00:00Z")],
                    } }))),
                ),
                ("search(", Ok(r#"{"data":{}}"#.to_owned())),
            ]
        };
        let meta = tempfile::tempdir().unwrap();
        let older = |runner: &Script| {
            let asked = runner.asked.borrow();

            asked.iter().filter(|line| line.contains("older:")).count()
        };
        let first = Script::new(replies());
        let second = Script::new(replies());

        assert_eq!(
            linked_in(meta.path(), &first, &["ENG-3"]),
            (Ok(()), vec![Some(7)])
        );
        assert_eq!(
            linked_in(meta.path(), &second, &["ENG-3"]),
            (Ok(()), vec![Some(7)])
        );
        assert_eq!((older(&first), older(&second)), (1, 0));
    }

    #[test]
    fn a_failed_history_page_keeps_its_matches_and_is_where_the_next_read_resumes() {
        let older = |nodes: Value| {
            repository(&json!({ "older": {
                "pageInfo": { "hasNextPage": true, "endCursor": "c2" }, "nodes": nodes
            } }))
        };
        let open = || {
            Ok(repository(&json!({ "merged": {
                "pageInfo": { "hasNextPage": true, "endCursor": "c1" }, "nodes": []
            } })))
        };
        let detail = || {
            (
                "p7:pullRequest",
                Ok(repository(&json!({ "p7": light(7, "MERGED", "x") }))),
            )
        };
        let search = || ("search(", Ok(r#"{"data":{}}"#.to_owned()));
        let meta = tempfile::tempdir().unwrap();
        let first = Script::new(vec![
            detail(),
            (
                r#"after:"c1""#,
                Ok(older(json!([light(7, "MERGED", "feature-ENG-3-fix")]))),
            ),
            (r#"after:"c2""#, Err("HTTP 502")),
            ("states:OPEN", open()),
            search(),
        ]);
        let second = Script::new(vec![detail(), ("states:OPEN", open()), search()]);
        let (read, numbers) = linked_in(meta.path(), &first, &["ENG-3"]);

        read.unwrap_err();
        assert_eq!(numbers, vec![Some(7)]);
        assert_eq!(
            linked_in(meta.path(), &second, &["ENG-3"]),
            (Ok(()), vec![Some(7)])
        );
        let asked = second.asked.borrow();

        assert!(asked.iter().any(|line| line.contains(r#"after:"c2""#)));
        assert!(!asked.iter().any(|line| line.contains(r#"after:"c1""#)));
    }

    #[test]
    fn a_top_up_past_the_page_budget_is_finished_by_the_next_read() {
        let merged = |cursor: Option<&str>, at: &str| {
            let mut pr = light(9, "MERGED", "main-fix");

            pr["updatedAt"] = json!(at);
            Ok(repository(&json!({ "merged": {
                "pageInfo": { "hasNextPage": cursor.is_some(), "endCursor": cursor },
                "nodes": [pr],
            } })))
        };
        let search = || ("search(", Ok(r#"{"data":{}}"#.to_owned()));
        let meta = tempfile::tempdir().unwrap();
        let first = Script::new(vec![
            ("states:OPEN", merged(None, "2026-01-01T00:00:00Z")),
            search(),
        ]);
        let long = Script::new(vec![
            (
                r#"after:"c""#,
                Ok(repository(&json!({ "older": {
                    "pageInfo": { "hasNextPage": true, "endCursor": "c" }, "nodes": []
                } }))),
            ),
            ("states:OPEN", merged(Some("c"), "2026-03-01T00:00:00Z")),
            search(),
        ]);
        let next = Script::new(vec![
            ("states:OPEN", merged(None, "2026-03-02T00:00:00Z")),
            search(),
        ]);

        for runner in [&first, &long, &next] {
            linked_in(meta.path(), runner, &["ENG-3"]).0.unwrap();
        }
        let asked = next.asked.borrow();

        assert!(asked.iter().any(|line| line.contains(r#"after:"c""#)));
    }

    #[test]
    fn a_failed_search_keeps_what_the_others_found() {
        let runner = Script::new(vec![
            (
                "p1:pullRequest",
                Ok(repository(&json!({ "p1": light(1, "MERGED", "ENG-1") }))),
            ),
            ("head:ENG-11", Err("HTTP 502")),
            (
                "search(",
                Ok(
                    json!({ "data": { "s0": { "nodes": [light(1, "MERGED", "ENG-1")] } } })
                        .to_string(),
                ),
            ),
        ]);
        let keys = [
            "ENG-1", "ENG-2", "ENG-3", "ENG-4", "ENG-5", "ENG-6", "ENG-7", "ENG-8", "ENG-9",
            "ENG-10", "ENG-11",
        ];
        let (read, numbers) = linked(&runner, &keys);

        assert_eq!(
            read,
            Err("searching the merged PRs of acme/app failed: HTTP 502".to_owned())
        );
        assert_eq!(numbers.first(), Some(&Some(1)));
    }

    #[test]
    fn a_rate_limit_ends_the_reads() {
        let runner = Script::new(vec![("states:OPEN", Err("API rate limit exceeded"))]);
        let (read, numbers) = linked(&runner, &["ENG-1"]);

        assert_eq!(
            read,
            Err("reading the PRs of acme/app failed: API rate limit exceeded".to_owned())
        );
        assert_eq!(numbers, [None]);
        assert_eq!(runner.asked.borrow().len(), 1);
    }

    #[test]
    fn a_ticket_takes_the_pr_naming_it_and_an_unread_repo_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = OneRepo(
            r#"{"data":{"repository":{"p7":{"number":7,"url":"u","state":"OPEN"},"p9":{"number":9,"url":"u","state":"MERGED"},"merged":{"nodes":[{"number":9,"state":"MERGED","headRefName":"ENG-4-done"}]},"open":{"nodes":[{"number":7,"state":"OPEN","headRefName":"ENG-2-fix"},{"number":8,"state":"OPEN","headRefName":"ENG-3-fork","isCrossRepository":true}]}}}}"#,
        );
        let vars = |_: &str| None;
        let now = || 1_000;
        let ctx = Ctx {
            bots: crate::testkit_bots::BOTS,
            runner: &runner,
            values: &values,
            vars: &vars,
            now: &now,
        };
        let mut rows = ["ENG-2", "ENG-3", "ENG-4"].map(|key| json!({ "id": key }));
        let slugs = ["acme/gone".to_owned(), "acme/app".to_owned()];
        let found = add_key_facts(&ctx, &slugs, &mut rows);

        assert_eq!(
            found,
            Err("reading the PRs of acme/gone failed: HTTP 502".to_owned())
        );
        assert_eq!(
            rows.map(|row| row.pointer("/pr/number").and_then(Value::as_u64)),
            [Some(7), None, None]
        );
    }

    fn pr(state: &str, updated: &str, number: u64) -> Value {
        json!({ "number": number, "url": "u", "state": state, "updatedAt": updated })
    }

    #[test]
    fn an_open_pr_wins_over_a_later_merged_one_and_closed_is_none() {
        let prs = [
            pr("OPEN", "2026-01-01", 1),
            pr("MERGED", "2026-01-03", 2),
            pr("CLOSED", "2026-01-04", 3),
            pr("OPEN", "2026-01-02", 4),
        ];

        assert_eq!(pick(prs.iter()).map(|found| found.number), Some(4));
        assert_eq!(pick([pr("CLOSED", "2026-01-04", 3)].iter()), None);
    }

    #[test]
    fn a_dismissed_or_re_requested_approval_needs_a_new_one() {
        let review =
            |login: &str, state: &str| json!({ "author": { "login": login }, "state": state });
        let asked = |login: &str| json!({ "requestedReviewer": { "login": login } });
        let found = reviewers_of(&json!({
            "author": { "login": "me" },
            "latestOpinionatedReviews": { "nodes": [
                review("ann", "APPROVED"), review("bo", "DISMISSED"), review("cy", "APPROVED"),
                review("di", "CHANGES_REQUESTED"),
                { "author": { "login": "ci", "__typename": "Bot" }, "state": "APPROVED" },
            ] },
            "latestReviews": { "nodes": [review("ann", "COMMENTED"), review("me", "COMMENTED"), review("ed", "COMMENTED")] },
            "reviewRequests": { "nodes": [asked("cy"), asked("di"), asked("fay")] },
        }));
        let states: Vec<(&str, &str)> = found
            .iter()
            .map(|reviewer| (reviewer.login.as_str(), reviewer.state.as_str()))
            .collect();

        assert_eq!(
            states,
            [
                ("ann", "approved"),
                ("bo", "reapprove"),
                ("cy", "reapprove"),
                ("di", "requested"),
                ("ed", "commented"),
                ("fay", "requested"),
            ]
        );
    }

    #[test]
    fn only_open_blockers_fill_a_row_that_has_none() {
        let issue = json!({ "blockedBy": { "nodes": [
            { "number": 4, "state": "OPEN" },
            { "number": 5, "state": "CLOSED" },
        ] } });
        let mut rows = [json!({ "blockedBy": [] }), json!({ "blockedBy": ["9"] })];

        for row in &mut rows {
            set_blockers(row, &issue);
        }

        assert_eq!(
            rows,
            [json!({ "blockedBy": ["4"] }), json!({ "blockedBy": ["9"] })]
        );
    }

    #[test]
    fn a_ticket_key_matches_on_its_own() {
        let cases = [
            ("eng-1-fix-it", true),
            ("fix(ENG-1): it", true),
            ("eng-12-other", false),
            ("beng-1", false),
        ];

        assert_eq!(cases.map(|(text, _)| (text, names(text, "ENG-1"))), cases);
    }

    #[test]
    fn a_failing_coderabbit_check_does_not_fail_the_pr() {
        let found = checks_of(
            crate::testkit_bots::BOTS,
            &json!({ "commits": { "nodes": [{ "commit": { "statusCheckRollup": {
            "state": "FAILURE",
            "contexts": { "nodes": [
                { "name": "build", "status": "COMPLETED", "conclusion": "SUCCESS" },
                { "context": "CodeRabbit", "state": "FAILURE" },
            ] },
        } } }] } }),
        );

        assert_eq!(found, Some(WorkChecks::Success));
    }
}
