//! The viewer's pending review on a pull request: line comments only its author sees until it is submitted.
//! GitHub allows one per pull request, so it is found before anything is added.

use serde_json::{Value, json};

use crate::failure::GhFailure;
use crate::reply_error::ReplyError;

/// Runs one GraphQL request and gives the reply body.
pub type Graphql<'a> = &'a dyn Fn(&str, Value) -> Result<Value, String>;

const FIND: &str = "query($owner:String!,$name:String!,$pr:Int!){ repository(owner:$owner,name:$name){ pullRequest(number:$pr){ \
id reviews(states:PENDING,first:1){ nodes{ id comments(first:100){ totalCount nodes{ path body originalLine originalCommit{ oid } } } } } } } }";
const OPEN: &str = "mutation($pr:ID!,$head:GitObjectID){ addPullRequestReview(input:{pullRequestId:$pr,commitOID:$head}){ pullRequestReview{ id } } }";
const ADD: &str = "mutation($review:ID!,$path:String!,$body:String!,$line:Int!,$side:DiffSide!,$startLine:Int,$startSide:DiffSide){ \
addPullRequestReviewThread(input:{pullRequestReviewId:$review,path:$path,body:$body,line:$line,side:$side,startLine:$startLine,startSide:$startSide}){ \
thread{ comments(first:1){ nodes{ id } } } } }";
const EDIT: &str = "mutation($id:ID!,$body:String!){ updatePullRequestReviewComment(input:{pullRequestReviewCommentId:$id,body:$body}){ pullRequestReviewComment{ id } } }";
const DISCARD: &str =
    "mutation($id:ID!){ deletePullRequestReviewComment(input:{id:$id}){ clientMutationId } }";
const DROP: &str = "mutation($id:ID!){ deletePullRequestReview(input:{pullRequestReviewId:$id}){ clientMutationId } }";
const SUBMIT: &str = "mutation($id:ID!,$event:PullRequestReviewEvent!,$body:String){ submitPullRequestReview(input:{pullRequestReviewId:$id,event:$event,body:$body}){ clientMutationId } }";

/// A comment on one line, or on the lines from `start` to `line` of one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineComment<'a> {
    pub path: &'a str,
    pub body: &'a str,
    pub line: u64,
    pub start: Option<u64>,
    /// `start` is on the removed side.
    pub start_left: bool,
    /// On the removed side.
    pub left: bool,
}

/// The pull request and, when the viewer has one, their pending review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub pr: String,
    pub review: Option<PendingReview>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingReview {
    pub id: String,
    pub comments: u64,
    /// The first 100 of them.
    pub notes: Vec<PendingNote>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingNote {
    pub path: String,
    pub body: String,
    pub line: u64,
    pub sha: Option<String>,
}

fn pending_note(node: &Value) -> Option<PendingNote> {
    Some(PendingNote {
        path: text(node, "/path")?,
        body: text(node, "/body")?,
        line: node
            .pointer("/originalLine")
            .and_then(Value::as_u64)
            .unwrap_or_default(),
        sha: text(node, "/originalCommit/oid"),
    })
}

fn text(node: &Value, pointer: &str) -> Option<String> {
    node.pointer(pointer)?.as_str().map(str::to_owned)
}

fn ask(run: Graphql<'_>, query: &str, variables: Value) -> Result<Value, GhFailure> {
    let reply = run(query, variables)?;
    let refused = reply
        .pointer("/errors/0")
        .map(|error| text(error, "/message").unwrap_or_else(|| "GitHub refused".to_owned()));

    refused.map_or(Ok(reply), |message| Err(ReplyError::GitHub(message).into()))
}

/// # Errors
/// GitHub could not be read, or holds no such pull request.
pub fn find(run: Graphql<'_>, slug: &str, number: u64) -> Result<Found, GhFailure> {
    let (owner, name) = slug
        .split_once('/')
        .ok_or_else(|| GhFailure::Usage(format!("not a repository: {slug}")))?;
    let reply = ask(
        run,
        FIND,
        json!({ "owner": owner, "name": name, "pr": number }),
    )?;
    let missing = || GhFailure::Missing(format!("GitHub returned no {slug}#{number}"));
    let pull = reply
        .pointer("/data/repository/pullRequest")
        .ok_or_else(missing)?;

    Ok(Found {
        pr: text(pull, "/id").ok_or_else(missing)?,
        review: pull.pointer("/reviews/nodes/0").and_then(|node| {
            Some(PendingReview {
                id: text(node, "/id")?,
                comments: node
                    .pointer("/comments/totalCount")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                notes: node
                    .pointer("/comments/nodes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(pending_note)
                    .collect(),
            })
        }),
    })
}

/// Add one thread to `review`, giving the new comment's id.
///
/// # Errors
/// GitHub refused the comment, as it does for a line outside the diff.
pub fn add_to(
    run: Graphql<'_>,
    review: &str,
    comment: LineComment<'_>,
) -> Result<String, GhFailure> {
    let side = if comment.left { "LEFT" } else { "RIGHT" };
    let start = comment
        .start
        .filter(|start| comment.start_left != comment.left || *start < comment.line);
    let start_side = if comment.start_left { "LEFT" } else { "RIGHT" };
    let reply = ask(
        run,
        ADD,
        json!({
            "review": review,
            "path": comment.path,
            "body": comment.body,
            "line": comment.line,
            "side": side,
            "startLine": start,
            "startSide": start.map(|_| start_side),
        }),
    )?;

    // GitHub answers a line it cannot place with a null thread and no error.
    text(
        &reply,
        "/data/addPullRequestReviewThread/thread/comments/nodes/0/id",
    )
    .ok_or(GhFailure::NotInDiff)
}

/// Whether `why` says GitHub cannot place the comment, so trying it again cannot help.
#[must_use]
pub fn unplaceable(why: &GhFailure) -> bool {
    matches!(why, GhFailure::NotInDiff) || why.to_string().contains("must be part of the diff")
}

/// Save `comment` in the pending review, opening one on `head` when there is none.
///
/// # Errors
/// GitHub could not be reached or refused it. A review opened for it is removed again.
pub fn add(
    run: Graphql<'_>,
    slug: &str,
    number: u64,
    head: Option<&str>,
    comment: LineComment<'_>,
) -> Result<String, GhFailure> {
    let found = find(run, slug, number)?;
    if let Some(review) = found.review {
        return add_to(run, &review.id, comment);
    }
    let opened = ask(run, OPEN, json!({ "pr": found.pr, "head": head }))?;
    let review = text(&opened, "/data/addPullRequestReview/pullRequestReview/id")
        .ok_or_else(|| GhFailure::Missing("GitHub opened no review".to_owned()))?;

    add_to(run, &review, comment).inspect_err(|_| {
        let _best_effort = ask(run, DROP, json!({ "id": review }));
    })
}

/// # Errors
/// GitHub refused the change.
pub fn edit(run: Graphql<'_>, id: &str, body: &str) -> Result<(), GhFailure> {
    ask(run, EDIT, json!({ "id": id, "body": body })).map(drop)
}

/// Delete a pending comment, and the pending review once it holds none: an empty one would block the next.
///
/// # Errors
/// GitHub refused the delete.
pub fn discard(run: Graphql<'_>, slug: &str, number: u64, id: &str) -> Result<(), GhFailure> {
    ask(run, DISCARD, json!({ "id": id }))?;
    let empty = find(run, slug, number)?
        .review
        .filter(|review| review.comments == 0);

    empty.map_or(Ok(()), |review| {
        ask(run, DROP, json!({ "id": review.id })).map(drop)
    })
}

/// Submit `review`; `event` is `COMMENT`, `APPROVE` or `REQUEST_CHANGES`.
///
/// # Errors
/// GitHub refused the submit; the review stays pending.
pub fn submit(run: Graphql<'_>, review: &str, event: &str, body: &str) -> Result<(), GhFailure> {
    ask(
        run,
        SUBMIT,
        json!({ "id": review, "event": event, "body": body }),
    )
    .map(drop)
}

/// Delete pending comments again, after a send that added them failed. Gives how many are left.
#[must_use]
pub fn withdraw(run: Graphql<'_>, ids: &[String]) -> usize {
    ids.iter()
        .filter(|id| ask(run, DISCARD, json!({ "id": id })).is_err())
        .count()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;

    /// Answers each request from `replies` in order, and keeps the mutation or query name of each.
    struct Script {
        replies: RefCell<Vec<Value>>,
        asked: RefCell<Vec<(String, Value)>>,
    }

    impl Script {
        fn new(replies: Vec<Value>) -> Self {
            Self {
                replies: RefCell::new(replies),
                asked: RefCell::default(),
            }
        }

        fn run(&self, query: &str, variables: Value) -> Value {
            let name = [FIND, OPEN, ADD, EDIT, DISCARD, DROP, SUBMIT]
                .iter()
                .zip(["find", "open", "add", "edit", "discard", "drop", "submit"])
                .find_map(|(known, name)| (*known == query).then_some(name))
                .unwrap_or("?");
            self.asked.borrow_mut().push((name.to_owned(), variables));
            self.replies.borrow_mut().remove(0)
        }

        fn names(&self) -> Vec<String> {
            self.asked
                .borrow()
                .iter()
                .map(|(name, _)| name.clone())
                .collect()
        }
    }

    fn found(review: Option<u64>) -> Value {
        let nodes: Vec<Value> = review
            .map(|count| json!({ "id": "R1", "comments": { "totalCount": count } }))
            .into_iter()
            .collect();
        json!({ "data": { "repository": { "pullRequest": { "id": "P1", "reviews": { "nodes": nodes } } } } })
    }

    fn added() -> Value {
        json!({ "data": { "addPullRequestReviewThread": { "thread": { "comments": { "nodes": [{ "id": "C1" }] } } } } })
    }

    fn opened() -> Value {
        json!({ "data": { "addPullRequestReview": { "pullRequestReview": { "id": "R2" } } } })
    }

    const RANGE: LineComment<'static> = LineComment {
        path: "a.rs",
        body: "why",
        line: 9,
        start: Some(7),
        start_left: false,
        left: false,
    };

    #[test]
    fn a_range_joins_the_pending_review_there_is() {
        let script = Script::new(vec![found(Some(1)), added()]);
        let got = add(
            &|query, vars| Ok(script.run(query, vars)),
            "o/r",
            3,
            Some("abc"),
            RANGE,
        );

        assert_eq!(
            (
                got.map_err(String::from),
                script.asked.borrow()[1].1.clone()
            ),
            (
                Ok("C1".to_owned()),
                json!({ "review": "R1", "path": "a.rs", "body": "why", "line": 9, "side": "RIGHT", "startLine": 7, "startSide": "RIGHT" })
            )
        );
    }

    #[test]
    fn a_refused_first_comment_leaves_no_empty_review() {
        let refused = json!({ "data": { "addPullRequestReviewThread": { "thread": null } } });
        let script = Script::new(vec![found(None), opened(), refused, json!({})]);
        let got = add(
            &|query, vars| Ok(script.run(query, vars)),
            "o/r",
            3,
            None,
            RANGE,
        );

        assert_eq!(
            (got.is_err(), script.names()),
            (
                true,
                ["find", "open", "add", "drop"].map(str::to_owned).to_vec()
            )
        );
    }

    #[test]
    fn a_withdraw_counts_the_comments_it_could_not_delete() {
        let refused = json!({ "errors": [{ "message": "no" }] });
        let script = Script::new(vec![json!({}), refused]);
        let ids = ["C1", "C2"].map(str::to_owned);

        assert_eq!(
            withdraw(&|query, vars| Ok(script.run(query, vars)), &ids),
            1
        );
    }

    #[rstest::rstest]
    #[case::last(0, &["discard", "find", "drop"])]
    #[case::others_left(2, &["discard", "find"])]
    fn discarding_drops_the_review_only_when_it_is_empty(#[case] left: u64, #[case] want: &[&str]) {
        let script = Script::new(vec![json!({}), found(Some(left)), json!({})]);

        assert_eq!(
            discard(&|query, vars| Ok(script.run(query, vars)), "o/r", 3, "C1")
                .map_err(String::from),
            Ok(())
        );
        assert_eq!(script.names(), want);
    }
}
