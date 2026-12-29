//! `prs act arm`: turn on GitHub auto-merge for one PR. It never merges a PR itself.

use ob_cli::worklist_values::Values;
use serde_json::Value;

use crate::pr_act::Gh;
use crate::pr_automerge::{Candidate, Checkout, login, pr_query, printed, stacked_on, text};

const STATE: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){autoMergeAllowed squashMergeAllowed mergeCommitAllowed rebaseMergeAllowed defaultBranchRef{name} pullRequest(number:$number){id state isDraft isCrossRepository baseRefName headRefName headRefOid reviewDecision author{login} autoMergeRequest{enabledAt} timelineItems(first:1,itemTypes:[AUTO_MERGE_DISABLED_EVENT]){nodes{__typename}}}}}";

// GitHub refuses this on a PR that could merge now, where `gh pr merge --auto` would merge it.
const ENABLE: &str = "mutation($id:ID!,$head:GitObjectID!,$method:PullRequestMergeMethod!){enablePullRequestAutoMerge(input:{pullRequestId:$id,expectedHeadOid:$head,mergeMethod:$method}){clientMutationId}}";

fn repo_hold(repo: &Value, me: &str, head: &str) -> Option<&'static str> {
    let pr = repo.get("pullRequest").unwrap_or(&Value::Null);
    let default = text(repo, "/defaultBranchRef/name");

    if repo.get("autoMergeAllowed") == Some(&Value::Bool(true)) {
        branch_hold(pr, default, head).or_else(|| consent_hold(pr, me))
    } else {
        Some("the repo does not allow auto-merge; turn on Allow auto-merge in its GitHub settings")
    }
}

fn branch_hold(pr: &Value, default: &str, head: &str) -> Option<&'static str> {
    if text(pr, "/state") != "OPEN" {
        Some("not open")
    } else if pr.get("isDraft") != Some(&Value::Bool(false)) {
        Some("a draft")
    } else if pr.get("isCrossRepository") != Some(&Value::Bool(false)) {
        Some("from a fork")
    } else if default.is_empty() || text(pr, "/baseRefName") != default {
        Some("not based on the default branch")
    } else if text(pr, "/headRefOid") != head {
        Some("the head moved")
    } else {
        None
    }
}

/// Whether its author still wants it merged by itself.
fn consent_hold(pr: &Value, me: &str) -> Option<&'static str> {
    let turned_off = pr
        .pointer("/timelineItems/nodes")
        .and_then(Value::as_array)
        .is_none_or(|events| !events.is_empty());

    if !text(pr, "/author/login").eq_ignore_ascii_case(me) {
        Some("someone else wrote it")
    } else if text(pr, "/reviewDecision") == "CHANGES_REQUESTED" {
        Some("changes were requested")
    } else if pr.get("autoMergeRequest").is_some_and(Value::is_object) {
        Some("auto-merge is already on")
    } else if turned_off {
        Some("auto-merge was turned off before")
    } else {
        None
    }
}

/// The first method the repo allows.
fn method(repo: &Value) -> Option<&'static str> {
    [
        ("squashMergeAllowed", "SQUASH"),
        ("mergeCommitAllowed", "MERGE"),
        ("rebaseMergeAllowed", "REBASE"),
    ]
    .into_iter()
    .find(|(key, _)| repo.get(*key) == Some(&Value::Bool(true)))
    .map(|(_, method)| method)
}

/// Turns auto-merge on, or says why not.
pub(crate) fn arm(
    gh: &dyn Gh,
    checkout: &dyn Checkout,
    candidate: &Candidate<'_>,
    values: &Values,
    now_ms: i64,
) -> Result<(), String> {
    let &Candidate {
        repo, number, head, ..
    } = candidate;
    let me = login(gh, values, now_ms)?;
    let reply = pr_query(gh, STATE, repo, number)?;
    let found = reply.pointer("/data/repository").unwrap_or(&Value::Null);

    if let Some(why) = repo_hold(found, &me, head) {
        return Err(format!("held: {why}"));
    }
    if stacked_on(gh, repo, text(found, "/pullRequest/headRefName"))? {
        return Err("held: another PR is stacked on it".to_owned());
    }
    if candidate
        .worktree
        .as_deref()
        .is_some_and(|dir| checkout.holds_unshipped(dir, head))
    {
        return Err("held: its worktree has work the PR does not".to_owned());
    }
    let method = method(found).ok_or("could not tell which merge method the repo allows")?;

    printed(
        gh,
        &[
            "api",
            "graphql",
            "-f",
            &format!("query={ENABLE}"),
            "-f",
            &format!("id={}", text(found, "/pullRequest/id")),
            "-f",
            &format!("head={head}"),
            "-f",
            &format!("method={method}"),
        ],
    )
    .map(drop)
    // GitHub's own refusal (an unstable PR, a ruleset) repeats every pass
    .map_err(|why| format!("held: {why}"))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;
    use crate::pr_act::Reply;

    struct Script {
        state: String,
        children: &'static str,
        calls: RefCell<Vec<Vec<String>>>,
    }

    impl Gh for Script {
        fn run(&self, args: &[String]) -> Reply {
            let stdout = match args.iter().any(|arg| arg.starts_with("query=query")) {
                true => self.state.clone(),
                false if args.iter().any(|arg| arg == "user") => "me".to_owned(),
                false if args.iter().any(|arg| arg == "list") => self.children.to_owned(),
                false => "{}".to_owned(),
            };
            self.calls.borrow_mut().push(args.to_vec());

            Reply {
                code: 0,
                stdout,
                stderr: String::new(),
            }
        }
    }

    struct Clean(bool);

    impl Checkout for Clean {
        fn holds_unshipped(&self, _dir: &Path, _head: &str) -> bool {
            !self.0
        }
    }

    fn armed(pointer: &str, value: Value, clean: bool) -> (Result<(), String>, bool) {
        armed_under("[]", pointer, value, clean)
    }

    fn armed_under(
        children: &'static str,
        pointer: &str,
        value: Value,
        clean: bool,
    ) -> (Result<(), String>, bool) {
        let mut repo = json!({
            "autoMergeAllowed": true, "squashMergeAllowed": true, "defaultBranchRef": { "name": "main" },
            "pullRequest": {
                "id": "PR_1", "state": "OPEN", "isDraft": false, "isCrossRepository": false,
                "baseRefName": "main", "headRefOid": "abc", "reviewDecision": "REVIEW_REQUIRED",
                "author": { "login": "Me" }, "autoMergeRequest": null, "timelineItems": { "nodes": [] }
            }
        });
        *repo.pointer_mut(pointer).expect("field") = value;
        let gh = Script {
            state: json!({ "data": { "repository": repo } }).to_string(),
            children,
            calls: RefCell::default(),
        };
        let meta = tempfile::tempdir().expect("tempdir");
        let candidate = Candidate {
            repo: "me/app",
            number: 1,
            head: "abc",
            worktree: Some(meta.path().to_owned()),
        };

        let said = arm(&gh, &Clean(clean), &candidate, &Values::new(meta.path()), 0);
        let enabled = gh
            .calls
            .borrow()
            .iter()
            .any(|call| call.iter().any(|arg| arg == "method=SQUASH"));

        (said, enabled)
    }

    #[test]
    fn turns_it_on_for_your_ready_pr() {
        assert_eq!(
            armed("/pullRequest/id", json!("PR_1"), true),
            (Ok(()), true)
        );
    }

    #[rstest]
    #[case::not_allowed("/autoMergeAllowed", json!(false), "the repo does not allow auto-merge; turn on Allow auto-merge in its GitHub settings")]
    #[case::draft("/pullRequest/isDraft", json!(true), "a draft")]
    #[case::stacked("/pullRequest/baseRefName", json!("feat/a"), "not based on the default branch")]
    #[case::pushed("/pullRequest/headRefOid", json!("def"), "the head moved")]
    #[case::not_yours("/pullRequest/author/login", json!("them"), "someone else wrote it")]
    #[case::changes("/pullRequest/reviewDecision", json!("CHANGES_REQUESTED"), "changes were requested")]
    #[case::turned_off("/pullRequest/timelineItems/nodes", json!([{ "__typename": "AutoMergeDisabledEvent" }]), "auto-merge was turned off before")]
    fn holds_and_says_why(#[case] pointer: &str, #[case] value: Value, #[case] why: &str) {
        assert_eq!(
            armed(pointer, value, true),
            (Err(format!("held: {why}")), false)
        );
    }

    #[test]
    fn holds_the_bottom_of_a_stack() {
        let why = "held: another PR is stacked on it".to_owned();

        assert_eq!(
            armed_under(r#"[{"number":2}]"#, "/pullRequest/id", json!("PR_1"), true),
            (Err(why), false)
        );
    }

    #[test]
    fn holds_while_the_worktree_has_unshipped_work() {
        let why = "held: its worktree has work the PR does not".to_owned();

        assert_eq!(
            armed("/pullRequest/id", json!("PR_1"), false),
            (Err(why), false)
        );
    }
}
