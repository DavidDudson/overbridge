use std::sync::Arc;

use ob_gh::GhClient;
use ob_proto::gui::{PrThread, PrThreadComment, PrThreads};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::action_run::{ThreadWrite, ThreadWriter};
use crate::handler::{Core, Reply};
use crate::pr_diff_run::{PrDiffHandle, named};

pub(crate) const PATH: &str = "/view/pr-threads";

const QUERY: &str = "query($owner:String!,$name:String!,$pr:Int!){ repository(owner:$owner,name:$name){ pullRequest(number:$pr){ \
reviewThreads(first:100){ pageInfo{hasNextPage} nodes{ id isResolved isOutdated path line diffSide \
comments(first:50){ pageInfo{hasNextPage} nodes{ body createdAt state author{__typename login} } } } } } } \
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
        comments: nodes(node, "/comments/nodes")
            .iter()
            .filter(|comment| comment.pointer("/state").and_then(Value::as_str) != Some("PENDING"))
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

fn request_of(write: ThreadWrite<'_>) -> (&'static str, Value) {
    match write {
        ThreadWrite::Reply { thread, body } => (REPLY, json!({ "id": thread, "body": body })),
        ThreadWrite::Resolve { thread } => (RESOLVE, json!({ "id": thread })),
    }
}

fn refusal_of(answered: &Value) -> Result<(), String> {
    answered.pointer("/errors/0").map_or(Ok(()), |error| {
        Err(text(error, "/message").unwrap_or_else(|| "GitHub refused the change".to_owned()))
    })
}

#[must_use]
pub fn writer(core: Arc<Core>) -> ThreadWriter {
    Arc::new(move |write| {
        let handle = core
            .pr_diff()
            .ok_or("The server has no GitHub access, so nothing was sent")?;
        let (query, variables) = request_of(write);
        let runtime = Handle::try_current().map_err(|error| error.to_string())?;
        let answered = runtime
            .block_on(handle.gh().graphql(query, &variables, true))
            .map_err(|error| error.to_string())?;

        refusal_of(&answered)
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
        };
        assert_eq!(
            found,
            PrThreads {
                threads: vec![PrThread {
                    id: "T1".to_owned(),
                    path: "a.rs".to_owned(),
                    line: Some(4),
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
    fn an_unsubmitted_comment_is_not_shown() {
        let comments = |state: &str| json!({ "nodes": [{ "body": "b", "createdAt": "t", "state": state, "author": null }] });
        let found = view_of(&reply(
            &json!([
                { "id": "mine", "path": "a.rs", "comments": comments("PENDING") },
                { "id": "posted", "path": "a.rs", "comments": comments("SUBMITTED") },
            ]),
            false,
        ));

        let ids: Vec<&str> = found
            .threads
            .iter()
            .map(|thread| thread.id.as_str())
            .collect();
        assert_eq!(ids, ["posted"]);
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
        let (reply, variables) = request_of(ThreadWrite::Reply {
            thread: "T1",
            body: "done",
        });
        let (resolve, _) = request_of(ThreadWrite::Resolve { thread: "T1" });

        assert!(reply.contains("addPullRequestReviewThreadReply"));
        assert!(resolve.contains("resolveReviewThread"));
        assert_eq!(variables, json!({ "id": "T1", "body": "done" }));
        assert_eq!(
            refusal_of(&json!({ "data": {}, "errors": [{ "message": "locked" }] })),
            Err("locked".to_owned())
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
