use std::path::{Path, PathBuf};

use ob_refresh::gh_facts;
use ob_refresh::worklist_values::Values;
use serde_json::Value;

use crate::pr_act::{Gh, Reply};

pub(crate) trait Checkout {
    fn holds_unshipped(&self, dir: &Path, head: &str) -> bool;
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct GitCheckout;

impl Checkout for GitCheckout {
    fn holds_unshipped(&self, dir: &Path, head: &str) -> bool {
        dir.exists()
            && (crate::git::run(dir, &["status", "--porcelain"])
                .is_none_or(|changed| !changed.is_empty())
                || crate::git::run(dir, &["merge-base", "--is-ancestor", "HEAD", head]).is_none())
    }
}

pub(crate) struct Candidate<'run> {
    pub repo: &'run str,
    pub number: u64,
    pub head: &'run str,
    pub worktree: Option<PathBuf>,
}

pub(crate) fn printed(gh: &dyn Gh, args: &[&str]) -> Result<String, String> {
    let words: Vec<String> = args.iter().map(|word| (*word).to_owned()).collect();
    let Reply {
        code,
        stdout,
        stderr,
    } = gh.run(&words);

    if code != 0 {
        return Err(format!(
            "gh {} failed: {}",
            args.first().copied().unwrap_or_default(),
            stderr.lines().next().unwrap_or_default()
        ));
    }
    Ok(stdout)
}

fn read(gh: &dyn Gh, args: &[&str]) -> Result<Value, String> {
    serde_json::from_str(&printed(gh, args)?).map_err(|err| format!("unreadable gh reply: {err}"))
}

pub(crate) fn text<'value>(value: &'value Value, pointer: &str) -> &'value str {
    value.pointer(pointer).and_then(Value::as_str).unwrap_or("")
}

fn pr_hold(pr: &Value, default: &str, head: &str) -> Option<&'static str> {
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
    } else if text(pr, "/mergeStateStatus") != "CLEAN" {
        Some("GitHub does not report it clean")
    } else if matches!(
        text(pr, "/reviewDecision"),
        "CHANGES_REQUESTED" | "REVIEW_REQUIRED"
    ) {
        Some("waiting on a review")
    } else {
        None
    }
}

/// Whether an open PR is based on the branch.
pub(crate) fn stacked_on(gh: &dyn Gh, repo: &str, branch: &str) -> Result<bool, String> {
    let children = read(
        gh,
        &[
            "pr", "list", "-R", repo, "--base", branch, "--state", "open", "--json", "number",
        ],
    )?;

    Ok(children.as_array().is_none_or(|list| !list.is_empty()))
}

const THREADS: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){reviewThreads(first:100){pageInfo{hasNextPage} nodes{isResolved}}}}}";

fn open_threads(gh: &dyn Gh, repo: &str, number: u64) -> Result<bool, String> {
    let reply = pr_query(gh, THREADS, repo, number)?;
    let threads = reply.pointer("/data/repository/pullRequest/reviewThreads");
    let nodes = threads
        .and_then(|found| found.get("nodes"))
        .and_then(Value::as_array);
    let all_read = threads.and_then(|found| found.pointer("/pageInfo/hasNextPage"))
        == Some(&Value::Bool(false));

    Ok(!all_read
        || nodes.is_none_or(|list| {
            list.iter()
                .any(|thread| thread.get("isResolved") != Some(&Value::Bool(true)))
        }))
}

const OPT_IN: &str = "<!-- ready-on-green -->";

const TOGGLES: &str = "query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){timelineItems(first:1,itemTypes:[READY_FOR_REVIEW_EVENT,CONVERT_TO_DRAFT_EVENT]){nodes{__typename}}}}}";

pub(crate) fn pr_query(gh: &dyn Gh, query: &str, repo: &str, number: u64) -> Result<Value, String> {
    let (owner, name) = repo.split_once('/').unwrap_or_default();

    read(
        gh,
        &[
            "api",
            "graphql",
            "-f",
            &format!("query={query}"),
            "-f",
            &format!("owner={owner}"),
            "-f",
            &format!("name={name}"),
            "-F",
            &format!("number={number}"),
        ],
    )
}

pub(crate) fn login(gh: &dyn Gh, values: &Values, now_ms: i64) -> Result<String, String> {
    let vars = |key: &str| std::env::var(key).ok();
    let mut failed = "unreadable gh reply".to_owned();
    let mut fetch = |args: &[&str]| {
        printed(gh, args)
            .map_err(|why| failed = why)
            .ok()
            .map(|out| out.trim().to_owned())
    };
    let me = gh_facts::login(values, &vars, now_ms, &mut fetch);

    me.ok_or(failed)
}

fn draft_hold(pr: &Value, me: &str, head: &str) -> Option<&'static str> {
    if text(pr, "/state") != "OPEN" {
        Some("not open")
    } else if pr.get("isDraft") != Some(&Value::Bool(true)) {
        Some("not a draft")
    } else if text(pr, "/headRefOid") != head {
        Some("the head moved")
    } else if !text(pr, "/author/login").eq_ignore_ascii_case(me) {
        Some("someone else wrote it")
    } else if !text(pr, "/body").lines().any(|line| line.trim() == OPT_IN) {
        Some("not opened for ready-on-green")
    } else {
        None
    }
}

/// Why a green draft stays a draft. Checks are the caller's fresh list read, for this head.
pub(crate) fn hold_draft(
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
    let pr = read(
        gh,
        &[
            "pr",
            "view",
            &number.to_string(),
            "-R",
            repo,
            "--json",
            "state,isDraft,headRefOid,author,body",
        ],
    )?;

    if let Some(why) = draft_hold(&pr, &me, head) {
        return Err(why.to_owned());
    }
    let toggles = pr_query(gh, TOGGLES, repo, number)?;
    let untouched = toggles
        .pointer("/data/repository/pullRequest/timelineItems/nodes")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);

    if !untouched {
        return Err("its draft state was changed by hand".to_owned());
    }
    if candidate
        .worktree
        .as_deref()
        .is_some_and(|dir| checkout.holds_unshipped(dir, head))
    {
        return Err("its worktree has work the PR does not".to_owned());
    }

    Ok(())
}

pub(crate) fn hold(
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
    let settings = read(
        gh,
        &["repo", "view", repo, "--json", "owner,defaultBranchRef"],
    )?;

    if !text(&settings, "/owner/login").eq_ignore_ascii_case(&me) {
        return Err("not a repo you own".to_owned());
    }
    let pr = read(
        gh,
        &[
            "pr",
            "view",
            &number.to_string(),
            "-R",
            repo,
            "--json",
            "state,isDraft,isCrossRepository,baseRefName,headRefName,headRefOid,mergeStateStatus,reviewDecision,author",
        ],
    )?;

    if let Some(why) = pr_hold(&pr, text(&settings, "/defaultBranchRef/name"), head) {
        return Err(why.to_owned());
    }
    if !text(&pr, "/author/login").eq_ignore_ascii_case(&me) {
        return Err("someone else wrote it".to_owned());
    }
    if stacked_on(gh, repo, text(&pr, "/headRefName"))? {
        return Err("another PR is stacked on it".to_owned());
    }
    if open_threads(gh, repo, number)? {
        return Err("a review thread is open".to_owned());
    }
    if candidate
        .worktree
        .as_deref()
        .is_some_and(|dir| checkout.holds_unshipped(dir, head))
    {
        return Err("its worktree has work the PR does not".to_owned());
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    struct Script(RefCell<Vec<Value>>);

    impl Gh for Script {
        fn run(&self, _: &[String]) -> Reply {
            Reply {
                code: 0,
                stdout: {
                    let next = self.0.borrow_mut().remove(0);

                    next.as_str()
                        .map_or_else(|| next.to_string(), str::to_owned)
                },
                stderr: String::new(),
            }
        }
    }

    struct Unshipped(bool);

    impl Checkout for Unshipped {
        fn holds_unshipped(&self, _: &Path, _: &str) -> bool {
            self.0
        }
    }

    fn pr(change: (&str, Value)) -> Value {
        let mut pr = json!({
            "state": "OPEN", "isDraft": false, "isCrossRepository": false, "baseRefName": "main",
            "headRefName": "feat/a", "headRefOid": "abc", "mergeStateStatus": "CLEAN", "reviewDecision": "",
            "author": { "login": "me" }
        });
        pr[change.0] = change.1;
        pr
    }

    #[rstest]
    #[case::untouched(true, "why\n<!-- ready-on-green -->", json!([]), false, None)]
    #[case::held_draft(true, "why", json!([]), false, Some("not opened for ready-on-green"))]
    #[case::only_quoted(true, "add `<!-- ready-on-green -->` to opt in", json!([]), false, Some("not opened for ready-on-green"))]
    #[case::already_ready(false, "why\n<!-- ready-on-green -->", json!([]), false, Some("not a draft"))]
    #[case::turned_back(true, "why\n<!-- ready-on-green -->", json!([{ "__typename": "ConvertToDraftEvent" }]), false, Some("its draft state was changed by hand"))]
    #[case::unshipped(true, "why\n<!-- ready-on-green -->", json!([]), true, Some("its worktree has work the PR does not"))]
    fn a_green_draft_is_readied_only_when_nobody_touched_it(
        #[case] draft: bool,
        #[case] body: &str,
        #[case] toggles: Value,
        #[case] unshipped: bool,
        #[case] want: Option<&str>,
    ) {
        let dir = tempfile::tempdir().expect("tempdir");
        let values = Values::new(dir.path());
        let mut view = pr(("isDraft", json!(draft)));
        view["body"] = json!(body);
        let gh = Script(RefCell::new(vec![
            json!("me"),
            view,
            json!({ "data": { "repository": { "pullRequest": { "timelineItems": { "nodes": toggles } } } } }),
        ]));
        let candidate = Candidate {
            repo: "me/app",
            number: 1,
            head: "abc",
            worktree: Some(dir.path().to_path_buf()),
        };

        let held = hold_draft(&gh, &Unshipped(unshipped), &candidate, &values, 0).err();

        assert_eq!(held.as_deref(), want);
    }

    #[test]
    fn a_dirty_or_ahead_worktree_holds_unshipped_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let git = |args: &[&str]| {
            let mut words = vec![
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ];
            words.extend(args);
            crate::git::run(dir.path(), &words).expect("git")
        };
        let held = |head: &str| GitCheckout.holds_unshipped(dir.path(), head);
        git(&["init", "-q"]);
        git(&["commit", "-q", "--allow-empty", "-m", "one"]);
        let pushed = git(&["rev-parse", "HEAD"]);

        assert!(!held(&pushed));
        std::fs::write(dir.path().join("new"), "x").expect("write");
        assert!(held(&pushed));
        git(&["add", "new"]);
        git(&["commit", "-q", "-m", "two"]);
        assert!(held(&pushed));
        assert!(!GitCheckout.holds_unshipped(&dir.path().join("gone"), &pushed));
    }

    fn threads(resolved: &[bool]) -> Value {
        let nodes: Vec<Value> = resolved
            .iter()
            .map(|done| json!({ "isResolved": done }))
            .collect();

        json!({ "data": { "repository": { "pullRequest": {
            "reviewThreads": { "pageInfo": { "hasNextPage": false }, "nodes": nodes }
        } } } })
    }

    #[test]
    fn an_open_thread_is_read_live() {
        let gh = Script(RefCell::new(vec![threads(&[true, false])]));

        assert_eq!(open_threads(&gh, "me/app", 1), Ok(true));
    }

    #[rstest]
    #[case::ready("Me", ("state", json!("OPEN")), json!([]), false, None)]
    #[case::someone_elses_repo("org", ("state", json!("OPEN")), json!([]), false, Some("not a repo you own"))]
    #[case::draft("me", ("isDraft", json!(true)), json!([]), false, Some("a draft"))]
    #[case::stack_layer("me", ("baseRefName", json!("feat/base")), json!([]), false, Some("not based on the default branch"))]
    #[case::pushed_since("me", ("headRefOid", json!("def")), json!([]), false, Some("the head moved"))]
    #[case::failing_optional_check("me", ("mergeStateStatus", json!("UNSTABLE")), json!([]), false, Some("GitHub does not report it clean"))]
    #[case::changes_requested("me", ("reviewDecision", json!("CHANGES_REQUESTED")), json!([]), false, Some("waiting on a review"))]
    #[case::has_a_child("me", ("state", json!("OPEN")), json!([{ "number": 2 }]), false, Some("another PR is stacked on it"))]
    #[case::unpushed_work("me", ("state", json!("OPEN")), json!([]), true, Some("its worktree has work the PR does not"))]
    #[case::another_author("me", ("author", json!({ "login": "dependabot" })), json!([]), false, Some("someone else wrote it"))]
    fn holds_back(
        #[case] owner: &str,
        #[case] change: (&str, Value),
        #[case] children: Value,
        #[case] unshipped: bool,
        #[case] want: Option<&str>,
    ) {
        let gh = Script(RefCell::new(vec![
            json!("me"),
            json!({ "owner": { "login": owner }, "defaultBranchRef": { "name": "main" } }),
            pr(change),
            children,
            threads(&[true]),
        ]));
        let candidate = Candidate {
            repo: "me/app",
            number: 1,
            head: "abc",
            worktree: Some(PathBuf::from("/ws/app")),
        };

        let dir = tempfile::tempdir().expect("tempdir");
        let values = Values::new(dir.path());

        let got = hold(&gh, &Unshipped(unshipped), &candidate, &values, 0);

        assert_eq!(got.err().as_deref(), want);
    }
}
