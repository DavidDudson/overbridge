use std::sync::Arc;

use ob_forge::{Graphql, LineComment};
use ob_proto::gui::{PrThread, PrThreadComment, PrThreads};
use ob_provider_github_run::{
    GhClient, add_pending, discard_pending, edit_pending, find_pending, submit_pending,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::action_run::{ThreadWrite, ThreadWriter};
use crate::handler::{Core, Reply};
use crate::pr_diff_run::{PrDiffHandle, named};

pub(crate) const PATH: &str = "/view/pr-threads";

const QUERY: &str = "query($owner:String!,$name:String!,$pr:Int!){ repository(owner:$owner,name:$name){ pullRequest(number:$pr){ \
reviewThreads(first:100){ pageInfo{hasNextPage} nodes{ id isResolved isOutdated path line startLine diffSide \
comments(first:50){ pageInfo{hasNextPage} nodes{ id body createdAt state originalLine originalCommit{oid} author{__typename login} } } } } } } \
rateLimit{cost remaining resetAt} }";

fn text(node: &Value, pointer: &str) -> Option<String> {
    node.pointer(pointer)?.as_str().map(str::to_owned)
}

fn flag(node: &Value, pointer: &str) -> bool {
    node.pointer(pointer).and_then(Value::as_bool) == Some(true)
}

fn nodes<'a>(node: &'a Value, pointer: &str) -> &'a [Value] {
    node.pointer(pointer)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

fn comment_of(node: &Value) -> PrThreadComment {
    PrThreadComment {
        author: text(node, "/author/login").unwrap_or_else(|| "ghost".to_owned()),
        bot: node.pointer("/author/__typename").and_then(Value::as_str) == Some("Bot"),
        at: text(node, "/createdAt").unwrap_or_default(),
        body: text(node, "/body").unwrap_or_default(),
        id: text(node, "/id").unwrap_or_default(),
        // GitHub shows a pending comment to its author only, so one here is the viewer's.
        pending: node.pointer("/state").and_then(Value::as_str) == Some("PENDING"),
    }
}

fn thread_of(node: &Value) -> Option<PrThread> {
    Some(PrThread {
        id: text(node, "/id")?,
        path: text(node, "/path")?,
        line: node.pointer("/line").and_then(Value::as_u64),
        old: node.pointer("/diffSide").and_then(Value::as_str) == Some("LEFT"),
        resolved: flag(node, "/isResolved"),
        outdated: flag(node, "/isOutdated"),
        start_line: node.pointer("/startLine").and_then(Value::as_u64),
        comments: nodes(node, "/comments/nodes")
            .iter()
            .map(comment_of)
            .collect(),
    })
    .filter(|thread| !thread.comments.is_empty())
}

fn failed(error: String) -> PrThreads {
    PrThreads {
        error: Some(error),
        ..PrThreads::default()
    }
}

fn view_of(reply: &Value) -> PrThreads {
    let Some(all) = reply.pointer("/data/repository/pullRequest/reviewThreads") else {
        return failed(
            text(reply, "/errors/0/message").unwrap_or_else(|| "GitHub returned no PR".to_owned()),
        );
    };
    let threads = nodes(all, "/nodes");
    PrThreads {
        cut: flag(all, "/pageInfo/hasNextPage")
            || threads
                .iter()
                .any(|thread| flag(thread, "/comments/pageInfo/hasNextPage")),
        threads: threads.iter().filter_map(thread_of).collect(),
        error: None,
    }
}

/// An old-side line numbers the PR's base, which a diff since a commit does not show, so such a thread is left on its file only.
fn narrowed(found: PrThreads, since: Option<&str>) -> PrThreads {
    if since.is_none() {
        return found;
    }
    PrThreads {
        threads: found
            .threads
            .into_iter()
            .map(|thread| PrThread {
                line: thread.line.filter(|_| !thread.old),
                ..thread
            })
            .collect(),
        ..found
    }
}

fn pending_variables(repo: &str, number: u64) -> Value {
    let (owner, name) = repo.split_once('/').unwrap_or_default();
    json!({ "owner": owner, "name": name, "pr": number })
}

async fn read(gh: &GhClient, repo: &str, number: u64) -> PrThreads {
    let Some((owner, name)) = repo.split_once('/') else {
        return failed(format!("not a repository: {repo}"));
    };
    let variables = json!({ "owner": owner, "name": name, "pr": number });
    match gh.graphql(QUERY, &variables, false).await {
        Ok(reply) => view_of(&reply),
        Err(error) => failed(error.to_string()),
    }
}

const REPLY: &str = "mutation($id:ID!,$body:String!){ addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$id,body:$body}){ comment{ url } } }";
const RESOLVE: &str =
    "mutation($id:ID!){ resolveReviewThread(input:{threadId:$id}){ thread{ isResolved } } }";

fn refusal_of(answered: &Value) -> Result<(), String> {
    answered.pointer("/errors/0").map_or(Ok(()), |error| {
        Err(text(error, "/message").unwrap_or_else(|| "GitHub refused the change".to_owned()))
    })
}

/// The arguments `ob_action` checked for a `pending-comment`.
#[derive(Debug, Deserialize)]
struct Pending {
    repo: String,
    number: u64,
    head: Option<String>,
    file: Option<String>,
    line: Option<u64>,
    start: Option<u64>,
    #[serde(default, rename = "startLeft")]
    start_left: bool,
    #[serde(default)]
    left: bool,
    id: Option<String>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    discard: bool,
}

fn pending(run: Graphql<'_>, args: &str) -> Result<(), String> {
    let asked: Pending = serde_json::from_str(args).map_err(|error| error.to_string())?;
    match (&asked.id, &asked.file, asked.line) {
        (Some(id), ..) if asked.discard => {
            discard_pending(run, &asked.repo, asked.number, id).map_err(String::from)
        }
        (Some(id), ..) => edit_pending(run, id, &asked.body).map_err(String::from),
        (None, Some(path), Some(line)) => add_pending(
            run,
            &asked.repo,
            asked.number,
            asked.head.as_deref(),
            LineComment {
                path,
                body: &asked.body,
                line,
                start: asked.start,
                start_left: asked.start_left,
                left: asked.left,
            },
        )
        .map(drop)
        .map_err(String::from),
        _ => Err("a new comment names a file and a line".to_owned()),
    }
}

fn submit(
    run: Graphql<'_>,
    repo: &str,
    number: &str,
    event: &str,
    body: &str,
) -> Result<(), String> {
    let number = number
        .parse()
        .map_err(|_bad| "not a PR number".to_owned())?;
    let review = find_pending(run, repo, number)?
        .review
        .ok_or_else(|| format!("you have no pending comments on {repo}#{number}"))?;
    submit_pending(run, &review.id, event, body).map_err(String::from)
}

fn written(run: Graphql<'_>, write: ThreadWrite<'_>) -> Result<(), String> {
    let thread = |query: &str, variables: Value| {
        run(query, variables).and_then(|answered| refusal_of(&answered))
    };
    match write {
        ThreadWrite::Reply { thread: id, body } => thread(REPLY, json!({ "id": id, "body": body })),
        ThreadWrite::Resolve { thread: id } => thread(RESOLVE, json!({ "id": id })),
        ThreadWrite::Pending { args } => pending(run, args),
        ThreadWrite::Submit {
            repo,
            number,
            event,
            body,
        } => submit(run, repo, number, event, body),
    }
}

/// The repo of a review thread, so a reply is judged by who can read it.
const THREAD_REPO: &str = "query($id:ID!){ node(id:$id){ ... on PullRequestReviewThread{ repository{ nameWithOwner } } } }";

/// Whether a text may be written to the repo, when it is known.
type Judge<'a> = &'a dyn Fn(Option<&str>, &str) -> Result<(), String>;

/// Refuses a write whose text `gate` does not let into its repo. A repo that cannot be read is judged as public.
fn publishable(run: Graphql<'_>, write: ThreadWrite<'_>, gate: Judge<'_>) -> Result<(), String> {
    match write {
        ThreadWrite::Reply { thread, body } => {
            let repo = run(THREAD_REPO, json!({ "id": thread }))
                .ok()
                .and_then(|found| text(&found, "/data/node/repository/nameWithOwner"));
            gate(repo.as_deref(), body)
        }
        ThreadWrite::Pending { args } => {
            let asked: Pending = serde_json::from_str(args).map_err(|error| error.to_string())?;
            if asked.discard {
                Ok(())
            } else {
                gate(Some(&asked.repo), &asked.body)
            }
        }
        ThreadWrite::Submit { repo, body, .. } => gate(Some(repo), body),
        ThreadWrite::Resolve { .. } => Ok(()),
    }
}

#[must_use]
pub fn writer(core: Arc<Core>) -> ThreadWriter {
    Arc::new(move |write| {
        let handle = core
            .pr_diff()
            .ok_or("The server has no GitHub access, so nothing was sent")?;
        let runtime = Handle::try_current().map_err(|error| error.to_string())?;

        let run = |query: &str, variables: Value| {
            runtime
                .block_on(handle.gh().graphql(query, &variables, true))
                .map_err(|error| error.to_string())
        };
        if ob_proc::next_major() {
            let root = ob_cmd::private::root()?;
            publishable(&run, write, &|slug, text| {
                ob_cmd::private::fields(&root, slug, &[("body", text)])
            })?;
        }
        let posting = match write {
            ThreadWrite::Submit {
                repo, number, body, ..
            } => number.parse().ok().map(|number| {
                let variables = pending_variables(repo, number);
                let mut notes =
                    crate::pr_feedback::pending_notes(&run, QUERY, &variables, repo, number);
                notes.extend(crate::pr_feedback::body_note(repo, number, body));
                (repo, number, notes)
            }),
            ThreadWrite::Reply { .. }
            | ThreadWrite::Resolve { .. }
            | ThreadWrite::Pending { .. } => None,
        };
        written(&run, write)?;
        if let Some((repo, number, notes)) = posting {
            crate::pr_feedback::keep(repo, number, &notes);
        }
        // a submitted review changes what the cached lists and items say
        if let (ThreadWrite::Submit { repo, number, .. }, Some(cached)) = (write, core.gh()) {
            let query = format!("repo={repo}&numbers={number}");
            runtime.block_on(crate::gh_run::answer_invalidate(cached, Some(&query)));
        }
        Ok(())
    })
}

pub(crate) async fn answer(handle: &PrDiffHandle, query: Option<&str>) -> Reply {
    let Some((repo, number, since)) = named(query) else {
        return Reply::json(400, &json!({ "error": "repo and number are needed" }));
    };
    let found = narrowed(read(handle.gh(), repo, number).await, since);
    Reply::json(200, &serde_json::to_value(found).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn reply(threads: &Value, more: bool) -> Value {
        json!({ "data": { "repository": { "pullRequest": { "reviewThreads": {
            "pageInfo": { "hasNextPage": more }, "nodes": threads,
        } } } } })
    }

    #[test]
    fn a_thread_keeps_its_side_state_and_comments() {
        let found = view_of(&reply(
            &json!([{
                "id": "T1", "path": "a.rs", "line": 4, "diffSide": "LEFT",
                "isResolved": true, "isOutdated": false,
                "comments": { "pageInfo": { "hasNextPage": false }, "nodes": [
                    { "body": "why?", "createdAt": "t1", "author": { "__typename": "Bot", "login": "lint" } },
                    { "body": "gone", "createdAt": "t2", "author": null },
                ] },
            }]),
            false,
        ));

        let comment = |author: &str, bot, at: &str, body: &str| PrThreadComment {
            author: author.to_owned(),
            bot,
            at: at.to_owned(),
            body: body.to_owned(),
            id: String::new(),
            pending: false,
        };
        assert_eq!(
            found,
            PrThreads {
                threads: vec![PrThread {
                    id: "T1".to_owned(),
                    path: "a.rs".to_owned(),
                    line: Some(4),
                    start_line: None,
                    old: true,
                    resolved: true,
                    outdated: false,
                    comments: vec![
                        comment("lint", true, "t1", "why?"),
                        comment("ghost", false, "t2", "gone"),
                    ],
                }],
                cut: false,
                error: None,
            }
        );
    }

    #[test]
    fn a_diff_since_a_commit_takes_no_old_side_line() {
        let thread = |id: &str, side: &str| json!({ "id": id, "path": "a.rs", "line": 4, "diffSide": side, "comments": { "nodes": [{ "body": "b" }] } });
        let all = view_of(&reply(
            &json!([thread("l", "LEFT"), thread("r", "RIGHT")]),
            false,
        ));
        let lines = |found: PrThreads| -> Vec<Option<u64>> {
            found.threads.iter().map(|thread| thread.line).collect()
        };

        assert_eq!(lines(narrowed(all.clone(), Some("a1"))), [None, Some(4)]);
        assert_eq!(lines(narrowed(all, None)), [Some(4), Some(4)]);
    }

    #[test]
    fn a_pending_comment_is_shown_with_its_id_and_range() {
        let found = view_of(&reply(
            &json!([{
                "id": "mine", "path": "a.rs", "line": 9, "startLine": 7,
                "comments": { "nodes": [{ "id": "C1", "body": "b", "createdAt": "t", "state": "PENDING", "author": null }] },
            }]),
            false,
        ));

        let [thread] = found.threads.as_slice() else {
            panic!("{found:?}");
        };
        let [comment] = thread.comments.as_slice() else {
            panic!("{thread:?}");
        };
        assert_eq!(
            (thread.start_line, comment.id.as_str(), comment.pending),
            (Some(7), "C1", true)
        );
    }

    #[test]
    fn a_refused_read_says_what_github_said() {
        let found = view_of(&json!({
            "data": { "repository": null },
            "errors": [{ "message": "Could not resolve to a Repository" }],
        }));

        assert_eq!(
            found.error.as_deref(),
            Some("Could not resolve to a Repository")
        );
    }

    #[test]
    fn each_write_is_its_own_mutation_and_github_errors_are_reported() {
        let asked = std::cell::RefCell::new(Vec::new());
        let run = |query: &str, variables: Value| {
            asked.borrow_mut().push((query.to_owned(), variables));
            Ok(json!({ "data": {} }))
        };
        let replied = written(
            &run,
            ThreadWrite::Reply {
                thread: "T1",
                body: "done",
            },
        );
        let resolved = written(&run, ThreadWrite::Resolve { thread: "T1" });

        assert_eq!((replied, resolved), (Ok(()), Ok(())));
        let asked = asked.borrow();
        assert!(asked[0].0.contains("addPullRequestReviewThreadReply"));
        assert!(asked[1].0.contains("resolveReviewThread"));
        assert_eq!(asked[0].1, json!({ "id": "T1", "body": "done" }));
        assert_eq!(
            refusal_of(&json!({ "data": {}, "errors": [{ "message": "locked" }] })),
            Err("locked".to_owned())
        );
    }

    #[test]
    fn a_reply_is_judged_by_the_repo_of_its_thread() {
        let run = |_: &str, _: Value| {
            Ok(json!({ "data": { "node": { "repository": { "nameWithOwner": "o/r" } } } }))
        };
        let asked = std::cell::RefCell::new(Vec::new());
        let gate = |slug: Option<&str>, body: &str| {
            asked
                .borrow_mut()
                .push((slug.map(str::to_owned), body.to_owned()));
            Err("refused".to_owned())
        };

        let got = publishable(
            &run,
            ThreadWrite::Reply {
                thread: "T1",
                body: "done",
            },
            &gate,
        );

        assert_eq!(got, Err("refused".to_owned()));
        assert_eq!(
            *asked.borrow(),
            [(Some("o/r".to_owned()), "done".to_owned())]
        );
    }

    #[test]
    fn a_submit_with_no_pending_review_says_so() {
        let run = |_: &str, _: Value| {
            Ok(
                json!({ "data": { "repository": { "pullRequest": { "id": "P1", "reviews": { "nodes": [] } } } } }),
            )
        };

        assert_eq!(
            written(
                &run,
                ThreadWrite::Submit {
                    repo: "o/r",
                    number: "3",
                    event: "APPROVE",
                    body: "",
                },
            ),
            Err("you have no pending comments on o/r#3".to_owned())
        );
    }

    #[test]
    fn more_pages_are_said_and_a_missing_pr_is_an_error() {
        assert!(view_of(&reply(&json!([]), true)).cut);
        assert_eq!(
            view_of(&json!({ "data": { "repository": null } })).error,
            Some("GitHub returned no PR".to_owned())
        );
    }
}
