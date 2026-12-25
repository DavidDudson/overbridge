//! Who holds each work row and where its pull request stands, read after the boards. A row that cannot be read keeps
//! what the board said.

use ob_prlist::{CheckFact, CheckOutcome, ci_ignoring_rabbit};
use ob_proto::gui::{ReviewerState, WorkChecks, WorkComment, WorkPr, WorkPrState, WorkReviewer};
use serde_json::{Value, json};

use crate::worklist_board::Ctx;
use crate::worklist_waits::{BLOCKING, Walk};

/// Issues asked for in one query.
const BATCH: usize = 25;

/// Most characters kept of a review comment.
const BODY_CHARS: usize = 300;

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
            "pull requests",
            &format!(
                "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{{asked}}}}} fragment I on Issue{{assignees(first:1){{nodes{{login}}}} blockedBy(first:20){{nodes{{number state}}}} {BLOCKING} closedByPullRequestsReferences(first:5,includeClosedPrs:true){{nodes{{{PR_FIELDS}}}}}}}"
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
            let Some(issue) =
                number_of(row).and_then(|number| repository.get(format!("i{number}")))
            else {
                continue;
            };
            let owner = text(issue, "/assignees/nodes/0/login");
            let pr = pick(nodes(issue, "/closedByPullRequestsReferences/nodes"));

            set(row, owner, pr);
            set_blockers(row, issue);
            walk.take(&text(row, "/url").unwrap_or_default(), issue);
        }
    }

    failure.map_or(Ok(()), Err)
}

/// Sets `pr` on Jira rows from the open pull requests of `slugs` that name the ticket in their branch or title.
///
/// # Errors
///
/// Returns why a repo could not be read; the other repos are still applied.
pub(crate) fn add_key_facts(
    ctx: &Ctx<'_>,
    slugs: &[String],
    rows: &mut [Value],
) -> Result<(), String> {
    let mut open = Vec::new();
    let mut failure = None;

    if rows.is_empty() {
        return Ok(());
    }

    for slug in slugs {
        let query = format!(
            "query($owner:String!,$name:String!){{repository(owner:$owner,name:$name){{pullRequests(states:OPEN,first:50,orderBy:{{field:UPDATED_AT,direction:DESC}}){{nodes{{{PR_FIELDS}}}}}}}}}"
        );

        match repository_of(ctx, slug, "pull requests", &query) {
            Ok(repository) => open.extend(nodes(&repository, "/pullRequests/nodes").cloned()),
            Err(why) => failure = Some(why),
        }
    }

    for row in rows {
        let Some(key) = row.get("id").and_then(Value::as_str).map(str::to_owned) else {
            continue;
        };
        // a fork's PR can name any ticket, so it is not the ticket's work
        let ours = open
            .iter()
            .filter(|pr| pr.get("isCrossRepository") != Some(&Value::Bool(true)));
        let named = ours.filter(|pr| {
            names(&text(pr, "/headRefName").unwrap_or_default(), &key)
                || names(&text(pr, "/title").unwrap_or_default(), &key)
        });
        let pr = pick(named);

        set(row, None, pr);
    }

    failure.map_or(Ok(()), Err)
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
    let cmd = [
        "gh",
        "api",
        "graphql",
        "-f",
        &format!("query={query}"),
        "-F",
        &format!("owner={owner}"),
        "-F",
        &format!("name={name}"),
    ]
    .map(str::to_owned);
    let out = ctx.runner.run(&cmd);
    let failed = |why: &str| {
        format!(
            "reading the {what} of {slug} failed: {}",
            why.lines().next().unwrap_or("")
        )
    };

    if !out.ok {
        return Err(failed(if out.stderr.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        }));
    }
    serde_json::from_str::<Value>(&out.stdout)
        .ok()
        .and_then(|mut reply| reply.pointer_mut("/data/repository").map(Value::take))
        .filter(Value::is_object)
        .ok_or_else(|| failed("unexpected reply shape"))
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

fn text(value: &Value, path: &str) -> Option<String> {
    value
        .pointer(path)
        .and_then(Value::as_str)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

fn nodes<'a>(value: &'a Value, path: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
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
fn pick<'a>(prs: impl Iterator<Item = &'a Value>) -> Option<WorkPr> {
    prs.filter(|pr| matches!(text(pr, "/state").as_deref(), Some("OPEN" | "MERGED")))
        .max_by_key(|pr| {
            (
                text(pr, "/state").as_deref() == Some("OPEN"),
                text(pr, "/updatedAt"),
            )
        })
        .and_then(pr_of)
}

fn pr_of(pr: &Value) -> Option<WorkPr> {
    let open = text(pr, "/state").as_deref() == Some("OPEN");
    let state = if !open {
        WorkPrState::Merged
    } else if pr.get("isDraft") == Some(&Value::Bool(true)) {
        WorkPrState::Draft
    } else {
        WorkPrState::Open
    };

    Some(WorkPr {
        number: pr.get("number")?.as_u64()?,
        url: text(pr, "/url")?,
        state,
        checks: checks_of(pr),
        conflict: open && text(pr, "/mergeable").as_deref() == Some("CONFLICTING"),
        reviewers: reviewers_of(pr),
        unresolved: unresolved_of(pr),
    })
}

fn checks_of(pr: &Value) -> Option<WorkChecks> {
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

    match ci_ignoring_rabbit(text(pr, &format!("{ROLLUP}/state")).as_deref(), &facts) {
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
            let ok = cmd.iter().any(|arg| arg == "name=app");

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

    #[test]
    fn a_ticket_takes_the_pr_naming_it_and_an_unread_repo_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let values = Values::new(dir.path());
        let runner = OneRepo(
            r#"{"data":{"repository":{"pullRequests":{"nodes":[{"number":7,"url":"u","state":"OPEN","headRefName":"ENG-2-fix"},{"number":8,"url":"u","state":"OPEN","headRefName":"ENG-3-fork","isCrossRepository":true}]}}}}"#,
        );
        let vars = |_: &str| None;
        let now = || 1_000;
        let ctx = Ctx {
            runner: &runner,
            values: &values,
            vars: &vars,
            now: &now,
        };
        let mut rows = [json!({ "id": "ENG-2" }), json!({ "id": "ENG-3" })];
        let slugs = ["acme/gone".to_owned(), "acme/app".to_owned()];
        let found = add_key_facts(&ctx, &slugs, &mut rows);

        assert_eq!(
            found,
            Err("reading the pull requests of acme/gone failed: HTTP 502".to_owned())
        );
        assert_eq!(
            rows.map(|row| row.pointer("/pr/number").and_then(Value::as_u64)),
            [Some(7), None]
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
