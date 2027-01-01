use ob_forge::{CiRuns, Forge};
use ob_prlist::Bots;
use std::path::Path;

use ob_cli::{Env, GitCli};
use ob_config::CommentMode;
use ob_tickets::{ReplyProvider, Said};
use serde_json::Value;

use super::facts::{REPLY_MARKER, thread_from, unclaimed};
use super::{Host, REPLY, Real, SEPARATOR, first_line, id_ok};
use crate::NoServer;
use crate::audited::Audit;

const QUOTE_QUERY: &str = "query($id:ID!){ viewer{ login } node(id:$id){ __typename ... on PullRequestReviewThread{ id isResolved path line originalLine
  pullRequest{ number headRefName isCrossRepository repository{ nameWithOwner } }
  comments(first:100){ totalCount nodes{ body author{ login __typename } } } } } }";

/// What a drafted comment answers.
#[derive(Debug)]
enum Target<'id> {
    Thread,
    Issue { slug: &'id str, number: u64 },
    Ticket(&'static ReplyProvider),
}

fn target_of<'id>(id: &'id str, replies: &'static [ReplyProvider]) -> Option<Target<'id>> {
    let named = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['-', '.'])
            && part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
    };

    if let Some((slug, number)) = id.split_once('#') {
        let (owner, name) = slug.split_once('/')?;

        return (named(owner) && named(name))
            .then(|| number.parse().ok())
            .flatten()
            .map(|number| Target::Issue { slug, number });
    }

    if let Some(tracker) = replies.iter().find(|tracker| (tracker.claims)(id)) {
        return Some(Target::Ticket(tracker));
    }

    id_ok(id).then_some(Target::Thread)
}

#[derive(Debug, PartialEq, Eq)]
pub struct QuotedThread {
    pub place: String,
    pub comments: Vec<(String, String)>,
    pub holds: bool,
}

fn quote(
    host: &dyn Host,
    replies: &'static [ReplyProvider],
    ws: &str,
    id: &str,
) -> Result<QuotedThread, String> {
    let target = target_of(id, replies).ok_or_else(|| {
        let keys: Vec<&str> = replies.iter().map(|tracker| tracker.label).collect();

        format!(
            "expected a review thread id (the `threadId` of the pickup listing), owner/repo#number or {}",
            keys.join(" or ")
        )
    })?;

    if host.is_review(ws).map_err(|why| why.to_string())? {
        return Err(
            "this is a review environment: nothing is posted to GitHub from here".to_owned(),
        );
    }

    if !matches!(target, Target::Thread) {
        return Ok(QuotedThread {
            place: id.to_owned(),
            comments: Vec::new(),
            holds: false,
        });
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
        holds: false,
    })
}

fn post(
    host: &dyn Host,
    under_agent: bool,
    (replies, ws): (&'static [ReplyProvider], &str),
    (id, body, seen): (&str, &str, &[(String, String)]),
) -> Result<(), String> {
    if under_agent {
        return Err("only the user posts a reply: nothing was sent".to_owned());
    }
    if quote(host, replies, ws, id)?.comments != seen {
        return Err("the thread changed since this reply was written: nothing was sent".to_owned());
    }
    let unconfirmed =
        |why: &str| format!("the post was not confirmed, so check before approving again: {why}");

    let said = match target_of(id, replies) {
        Some(Target::Ticket(tracker)) => {
            let said: Said = (tracker.comment)(id, body, &|argv| host.tracker(argv));

            return said
                .ok
                .then_some(())
                .ok_or_else(|| unconfirmed(&said.stderr));
        }
        Some(Target::Issue { slug, number }) => {
            host.publishable(slug, &[("body", body)])?;
            host.gh(&[
                "api",
                &format!("repos/{slug}/issues/{number}/comments"),
                "-f",
                &format!("body={body}"),
            ])
        }
        _ => host.gh(&[
            "api",
            "graphql",
            "-f",
            &format!("query={REPLY}"),
            "-f",
            &format!("id={id}"),
            "-f",
            &format!("body={body}{SEPARATOR}{REPLY_MARKER}"),
        ]),
    };

    if said.ok {
        Ok(())
    } else {
        Err(unconfirmed(&first_line(&said)))
    }
}

/// Turns auto-merge off on the workspace's own PRs, which would otherwise merge past the draft.
fn disarm(host: &dyn Host, ws: &str) -> Result<(), String> {
    let held = host.held(ws).map_err(|refusal| refusal.0)?;

    held.iter()
        .flat_map(|repo| repo.prs.iter().map(move |pr| (&repo.slug, pr.to_string())))
        .try_for_each(|(slug, number)| {
            let view = [
                "pr",
                "view",
                &number,
                "-R",
                slug,
                "--json",
                "autoMergeRequest",
                "--jq",
                ".autoMergeRequest != null",
            ];
            let armed = host.gh(&view);
            let said = if armed.ok && armed.stdout.trim() == "true" {
                host.gh(&["pr", "merge", &number, "-R", slug, "--disable-auto"])
            } else {
                armed
            };

            said.ok.then_some(()).ok_or_else(|| {
                format!(
                    "could not turn off auto-merge on {slug}#{number}, so nothing was drafted: {}",
                    first_line(&said)
                )
            })
        })
}

/// The quote of a draft, holding merges under `comments.mode: proposal`.
fn held_quote(
    host: &dyn Host,
    mode: CommentMode,
    (replies, ws): (&'static [ReplyProvider], &str),
    id: &str,
) -> Result<QuotedThread, String> {
    let quoted = quote(host, replies, ws, id)?;

    if mode != CommentMode::Proposal {
        return Ok(quoted);
    }
    disarm(host, ws)?;

    Ok(QuotedThread {
        holds: true,
        ..quoted
    })
}

#[expect(
    clippy::missing_errors_doc,
    reason = "comments need the user's approval"
)]
pub fn reply_quote(
    env: &Env,
    bots: Bots,
    (runs, forge, replies): (CiRuns, Forge, &'static [ReplyProvider]),
    ws: &str,
    id: &str,
) -> Result<QuotedThread, String> {
    let mode = crate::audited::comment_mode(env, ob_proc::under_agent());

    if mode == CommentMode::None {
        return Err(ob_config::COMMENT_REFUSAL.to_owned());
    }
    let host = Real {
        bots,
        env,
        git: &GitCli,
        server: &NoServer,
        runs,
        forge,
    };

    held_quote(&host, mode, (replies, ws), id)
}

#[must_use]
pub fn post_reply(
    (env, bots): (&Env, Bots),
    (meta, runs, forge, replies): (&Path, CiRuns, Forge, &'static [ReplyProvider]),
    (ws, now_ms): (&str, u64),
    under_agent: bool,
    (id, body, seen): (&str, &str, &[(String, String)]),
) -> Option<String> {
    let host = Real {
        bots,
        env,
        git: &GitCli,
        server: &NoServer,
        runs,
        forge,
    };
    let outcome = post(&host, under_agent, (replies, ws), (id, body, seen));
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

    use ob_ghcli::GhOut;
    use ob_proto::state_view::StateError;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    const REPLIES: &[ReplyProvider] = &[ob_provider_jira_run::REPLY];
    use crate::pr_target::Refusal;
    use crate::pr_thread::Held;

    const ID: &str = "PRRT_kwDOabc123";

    struct World {
        claimed_pr: u64,
        stuck: bool,
        sent: RefCell<Vec<String>>,
    }

    impl World {
        fn pr(&self, verb: &str, args: &[&str]) -> GhOut {
            let merge = verb == "merge";
            self.sent.borrow_mut().extend(merge.then(|| args.join(" ")));

            GhOut {
                ok: !merge || !self.stuck,
                code: None,
                stdout: "true\n".to_owned(),
                stderr: String::new(),
            }
        }
    }

    impl Host for World {
        fn gh(&self, args: &[&str]) -> GhOut {
            if let ["pr", verb, ..] = args {
                return self.pr(verb, args);
            }
            let mutation = args
                .iter()
                .any(|arg| arg.starts_with("query=mutation") || arg.starts_with("repos/"));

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

        fn tracker(&self, argv: &[&str]) -> Said {
            self.sent.borrow_mut().push(argv.join(" "));

            Said {
                ok: true,
                ..Said::default()
            }
        }

        fn held(&self, _ws: &str) -> Result<Vec<Held>, Refusal> {
            Ok(vec![Held {
                slug: "o/r".to_owned(),
                prs: BTreeSet::from([self.claimed_pr]),
                branches: BTreeSet::new(),
            }])
        }

        fn is_review(&self, _ws: &str) -> Result<bool, StateError> {
            Ok(false)
        }

        fn refresh(&self, _slug: &str, _pr: u64) -> String {
            String::new()
        }
    }

    fn world(claimed_pr: u64) -> World {
        World {
            claimed_pr,
            stuck: false,
            sent: RefCell::new(Vec::new()),
        }
    }

    #[test]
    fn a_claimed_thread_is_quoted_with_its_place_and_author() {
        assert_eq!(
            quote(&world(7), REPLIES, "ws1", ID),
            Ok(QuotedThread {
                place: "o/r#7 src/a.rs:4".to_owned(),
                comments: vec![("ann".to_owned(), "why?".to_owned())],
                holds: false,
            })
        );
    }

    #[rstest]
    #[case::an_issue_or_pr("o/r#9", &["body=done"])]
    #[case::a_jira_key("ENG-12", &["jira issue comment add --no-input -- ENG-12 done"])]
    #[case::no_target("o/r#x", &[])]
    #[case::a_path_in_the_slug("o/..#1", &[])]
    fn a_drafted_comment_is_posted_where_it_names(#[case] target: &str, #[case] want: &[&str]) {
        let host = world(7);
        let sent = post(&host, false, (REPLIES, "ws1"), (target, "done", &[]));

        assert_eq!(
            (sent.is_ok(), host.sent.into_inner()),
            (
                !want.is_empty(),
                want.iter().map(|body| (*body).to_owned()).collect()
            )
        );
    }

    #[rstest]
    #[case::proposal(CommentMode::Proposal, false, Some(true), &["pr merge 7 -R o/r --disable-auto"])]
    #[case::all(CommentMode::All, false, Some(false), &[])]
    #[case::stuck(CommentMode::Proposal, true, None, &["pr merge 7 -R o/r --disable-auto"])]
    fn only_a_proposal_holds_and_disarms_the_workspaces_prs(
        #[case] mode: CommentMode,
        #[case] stuck: bool,
        #[case] holds: Option<bool>,
        #[case] want: &[&str],
    ) {
        let host = World { stuck, ..world(7) };
        let quoted = held_quote(&host, mode, (REPLIES, "ws1"), "other/repo#3");

        assert_eq!(
            (
                quoted.ok().map(|quoted| quoted.holds),
                host.sent.into_inner()
            ),
            (holds, want.iter().map(|call| (*call).to_owned()).collect())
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
        let sent = post(&host, under_agent, (REPLIES, "ws1"), (ID, "done", &seen));

        assert_eq!(
            (sent.is_ok(), host.sent.into_inner()),
            (
                !want.is_empty(),
                want.iter().map(|body| (*body).to_owned()).collect()
            )
        );
    }
}
