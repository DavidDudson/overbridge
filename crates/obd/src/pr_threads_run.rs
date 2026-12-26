use ob_gh::GhClient;
use ob_proto::gui::{PrThread, PrThreadComment, PrThreads};
use serde_json::{Value, json};

use crate::handler::Reply;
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
            text(reply, "/errors/0/message")
                .unwrap_or_else(|| "GitHub returned no pull request".to_owned()),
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

pub(crate) async fn answer(handle: &PrDiffHandle, query: Option<&str>) -> Reply {
    let Some((repo, number, _)) = named(query) else {
        return Reply::json(400, &json!({ "error": "repo and number are needed" }));
    };
    let found = read(handle.gh(), repo, number).await;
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
    fn more_pages_are_said_and_a_missing_pr_is_an_error() {
        assert!(view_of(&reply(&json!([]), true)).cut);
        assert_eq!(
            view_of(&json!({ "data": { "repository": null } })).error,
            Some("GitHub returned no pull request".to_owned())
        );
    }
}
