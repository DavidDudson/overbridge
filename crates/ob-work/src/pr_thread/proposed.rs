use std::path::Path;

use ob_cli::{Env, GitCli};
use serde_json::Value;

use super::facts::{REPLY_MARKER, thread_from, unclaimed};
use super::{Host, REPLY, Real, SEPARATOR, first_line, id_ok};
use crate::NoServer;
use crate::audited::Audit;

const QUOTE_QUERY: &str = "query($id:ID!){ viewer{ login } node(id:$id){ __typename ... on PullRequestReviewThread{ id isResolved path line originalLine
  pullRequest{ number headRefName isCrossRepository repository{ nameWithOwner } }
  comments(first:100){ totalCount nodes{ body author{ login __typename } } } } } }";

#[derive(Debug, PartialEq, Eq)]
pub struct QuotedThread {
    pub place: String,
    pub comments: Vec<(String, String)>,
}

fn quote(host: &dyn Host, ws: &str, id: &str) -> Result<QuotedThread, String> {
    if !id_ok(id) {
        return Err(
            "expected a review thread id (the `threadId` of the pickup listing)".to_owned(),
        );
    }

    if host.is_review(ws) {
        return Err(
            "this is a review environment: nothing is posted to GitHub from here".to_owned(),
        );
    }
    let query = format!("query={QUOTE_QUERY}");
    let said = host.gh(&["api", "graphql", "-f", &query, "-f", &format!("id={id}")]);

    if !said.ok {
        return Err(format!("could not read the thread: {}", first_line(&said)));
    }
    let parsed: Value = serde_json::from_str(&said.stdout)
        .map_err(|_unreadable| "could not read the thread: gh printed no JSON".to_owned())?;
    let thread =
        thread_from(&parsed).ok_or_else(|| format!("{id} is not a PR review thread id"))?;
    let held = host.held(ws).map_err(|refusal| refusal.0)?;

    if let Some(why) = unclaimed(&thread, &held) {
        return Err(why);
    }

    if thread.truncated || thread.comments.is_empty() {
        return Err("could not read the whole thread. Refusing".to_owned());
    }
    let node = parsed.pointer("/data/node").unwrap_or(&Value::Null);
    let line = node
        .get("line")
        .and_then(Value::as_u64)
        .or_else(|| node.get("originalLine").and_then(Value::as_u64))
        .map_or_else(String::new, |line| format!(":{line}"));
    let comments = node
        .pointer("/comments/nodes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|comment| {
            let text = |at: &str| {
                comment
                    .pointer(at)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned()
            };

            (text("/author/login"), text("/body"))
        })
        .collect();

    Ok(QuotedThread {
        place: format!(
            "{}#{} {}{line}",
            thread.slug,
            thread.pr,
            node.get("path").and_then(Value::as_str).unwrap_or_default()
        ),
        comments,
    })
}

fn post(
    host: &dyn Host,
    under_agent: bool,
    ws: &str,
    (id, body, seen): (&str, &str, &[(String, String)]),
) -> Result<(), String> {
    if under_agent {
        return Err("only the user posts a reply: nothing was sent".to_owned());
    }
    if quote(host, ws, id)?.comments != seen {
        return Err("the thread changed since this reply was written: nothing was sent".to_owned());
    }
    let said = host.gh(&[
        "api",
        "graphql",
        "-f",
        &format!("query={REPLY}"),
        "-f",
        &format!("id={id}"),
        "-f",
        &format!("body={body}{SEPARATOR}{REPLY_MARKER}"),
    ]);

    if said.ok {
        Ok(())
    } else {
        Err(format!(
            "GitHub did not confirm the reply, so check the PR before approving again: {}",
            first_line(&said)
        ))
    }
}

#[expect(
    clippy::missing_errors_doc,
    reason = "comments need the user's approval"
)]
pub fn reply_quote(env: &Env, ws: &str, id: &str) -> Result<QuotedThread, String> {
    if let Some(why) = crate::audited::comment_refusal(env, ob_proc::under_agent()) {
        return Err(why.to_owned());
    }
    let host = Real {
        env,
        git: &GitCli,
        server: &NoServer,
    };

    quote(&host, ws, id)
}

#[must_use]
pub fn post_reply(
    env: &Env,
    meta: &Path,
    (ws, now_ms): (&str, u64),
    under_agent: bool,
    (id, body, seen): (&str, &str, &[(String, String)]),
) -> Option<String> {
    let host = Real {
        env,
        git: &GitCli,
        server: &NoServer,
    };
    let outcome = post(&host, under_agent, ws, (id, body, seen));
    let audit = Audit {
        history: meta.join("history"),
        ws,
        now_ms,
        action: "pr-reply",
    };
    let mut unrecorded = Vec::new();

    audit.record(
        id,
        outcome.is_ok(),
        outcome.as_ref().err().map(String::as_str),
        &mut unrecorded,
    );

    outcome.err()
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    use ob_gh::GhOut;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::pr_target::Refusal;
    use crate::pr_thread::Held;

    const ID: &str = "PRRT_kwDOabc123";

    struct World {
        claimed_pr: u64,
        sent: RefCell<Vec<String>>,
    }

    impl Host for World {
        fn gh(&self, args: &[&str]) -> GhOut {
            let mutation = args.iter().any(|arg| arg.starts_with("query=mutation"));

            if mutation {
                self.sent
                    .borrow_mut()
                    .extend(args.last().map(|arg| (*arg).to_owned()));
            }
            let thread = json!({"data": {"viewer": {"login": "me"}, "node": {
                "__typename": "PullRequestReviewThread", "id": ID, "isResolved": false,
                "path": "src/a.rs", "line": 4,
                "pullRequest": {"number": 7, "headRefName": "feat", "isCrossRepository": false,
                    "repository": {"nameWithOwner": "o/r"}},
                "comments": {"totalCount": 1, "nodes": [
                    {"body": "why?", "author": {"login": "ann", "__typename": "User"}}]}}}});

            GhOut {
                ok: true,
                code: None,
                stdout: thread.to_string(),
                stderr: String::new(),
            }
        }

        fn held(&self, _ws: &str) -> Result<Vec<Held>, Refusal> {
            Ok(vec![Held {
                slug: "o/r".to_owned(),
                prs: BTreeSet::from([self.claimed_pr]),
                branches: BTreeSet::new(),
            }])
        }

        fn is_review(&self, _ws: &str) -> bool {
            false
        }

        fn refresh(&self, _slug: &str, _pr: u64) -> String {
            String::new()
        }
    }

    fn world(claimed_pr: u64) -> World {
        World {
            claimed_pr,
            sent: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn a_claimed_thread_is_quoted_with_its_place_and_author() {
        assert_eq!(
            quote(&world(7), "ws1", ID),
            Ok(QuotedThread {
                place: "o/r#7 src/a.rs:4".to_owned(),
                comments: vec![("ann".to_owned(), "why?".to_owned())],
            })
        );
    }

    #[rstest]
    #[case::the_user(false, 7, "why?", &["body=done\n\n<!-- overbridge:audited-reply -->"])]
    #[case::an_agent(true, 7, "why?", &[])]
    #[case::an_unclaimed_pr(false, 8, "why?", &[])]
    #[case::a_changed_thread(false, 7, "revert it", &[])]
    fn a_reply_is_sent_only_for_the_user_on_a_claimed_pr(
        #[case] under_agent: bool,
        #[case] claimed_pr: u64,
        #[case] quoted: &str,
        #[case] want: &[&str],
    ) {
        let host = world(claimed_pr);
        let seen = [("ann".to_owned(), quoted.to_owned())];
        let sent = post(&host, under_agent, "ws1", (ID, "done", &seen));

        assert_eq!(
            (sent.is_ok(), host.sent.into_inner()),
            (
                !want.is_empty(),
                want.iter().map(|body| (*body).to_owned()).collect()
            )
        );
    }
}
