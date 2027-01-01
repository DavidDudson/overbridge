use std::path::{Path, PathBuf};
use std::process::Command;

use rstest::rstest;
use serde_json::{Value, json};

use super::{At, GhRead, GitTree, ReadError, Reads, Tree, branch_blockers, pr_blockers};

/// A tree that answers what it is told: `gh` and `git` are the process boundary.
struct Said {
    conflicts: Result<bool, ReadError>,
    tip: Result<Option<String>, ReadError>,
}

impl Tree for Said {
    fn remote_of(&self, _: &Path, _: &str) -> Result<Option<String>, ReadError> {
        Ok(None)
    }

    fn conflicts(&self, _: &Path, _: Option<&str>, _: &str, _: &str) -> Result<bool, ReadError> {
        self.conflicts.clone()
    }

    fn remote_tip(&self, _: &Path, _: &str, _: &str) -> Result<Option<String>, ReadError> {
        self.tip.clone()
    }

    fn local_tip(&self, _: &Path, branch: &str) -> Result<String, ReadError> {
        Ok(branch.to_owned())
    }
}

const CLEAN: Said = Said {
    conflicts: Ok(false),
    tip: Ok(None),
};

fn at() -> At {
    At {
        dir: ".".into(),
        remote: "origin".to_owned(),
    }
}

fn reads<'a>(gh: &'a GhRead<'a>, tree: &'a Said) -> Reads<'a> {
    Reads {
        forge: ob_provider_github_run::FORGE,
        bots: crate::testkit_bots::BOTS,
        gh,
        tree,
        repo: "o/r",
    }
}

fn pr(with: &Value) -> Value {
    let mut pr = json!({
        "number": 7, "state": "OPEN", "headRefOid": "abc", "baseRefName": "main",
        "mergeable": "MERGEABLE", "reviewDecision": "", "statusCheckRollup": [],
    });
    for (key, value) in with.as_object().into_iter().flatten() {
        pr[key] = value.clone();
    }

    pr
}

fn threads(resolved: bool) -> String {
    json!({"data": {"repository": {"pullRequest": {"reviewThreads": {
        "pageInfo": {"hasNextPage": false}, "nodes": [{"isResolved": resolved}],
    }}}}})
    .to_string()
}

#[rstest]
#[case::clean(json!({}), &[])]
#[case::merged(json!({"state": "MERGED", "reviewDecision": "CHANGES_REQUESTED"}), &[])]
#[case::no_state(json!({"state": null}), &["could not read its state: gh named no state"])]
#[case::changes(json!({"reviewDecision": "CHANGES_REQUESTED"}), &["a reviewer requested changes"])]
#[case::reported_conflict(json!({"mergeable": "CONFLICTING"}), &["conflicts with its base `main`"])]
#[case::failed_run(
    json!({"statusCheckRollup": [{"name": "test", "status": "COMPLETED", "conclusion": "FAILURE"}]}),
    &["failing check(s) on the head: test"]
)]
#[case::running(json!({"statusCheckRollup": [{"name": "test", "status": "IN_PROGRESS"}]}), &[])]
#[case::no_checks_read(json!({"statusCheckRollup": null}), &["could not read its checks: gh listed none"])]
fn a_pr_is_blocked_by_what_it_says(#[case] with: Value, #[case] want: &[&str]) {
    let gh = |_: &[&str]| Ok(threads(true));

    let found = pr_blockers(reads(&gh, &CLEAN), Some(&at()), &pr(&with));

    assert_eq!(found, want);
}

#[rstest]
#[case::open_thread(Ok(threads(false)), Ok(false), true, "1 unresolved review thread(s)")]
#[case::unread_threads(Err(ReadError::Gh("down".to_owned())), Ok(false), true, "could not read its review threads: down")]
#[case::retest(Ok(threads(true)), Ok(true), true, "conflicts with its base `main`")]
#[case::fetch_failed(
    Ok(threads(true)),
    Err(ReadError::Git("no origin".to_owned())),
    true,
    "could not read its merge with its base: no origin"
)]
#[case::no_clone(
    Ok(threads(true)),
    Ok(false),
    false,
    "could not read its merge with its base: there is no clone of the repo to re-test the merge in"
)]
fn a_pr_is_blocked_by_what_is_read_beside_it(
    #[case] reply: Result<String, ReadError>,
    #[case] conflicts: Result<bool, ReadError>,
    #[case] cloned: bool,
    #[case] want: &str,
) {
    let gh = |_: &[&str]| reply.clone();
    let tree = Said {
        conflicts,
        tip: Ok(None),
    };

    let found = pr_blockers(reads(&gh, &tree), cloned.then(at).as_ref(), &pr(&json!({})));

    assert_eq!(found, [want]);
}

#[rstest]
#[case::unpushed(Ok(None), &[])]
#[case::failed_head(Ok(Some("abc".to_owned())), &["failing check(s) on the head: lint"])]
#[case::unreadable(
    Err(ReadError::Git("offline".to_owned())),
    &["could not read its merge with its base: offline", "could not read its checks: offline"]
)]
fn a_new_pr_is_blocked_by_its_pushed_head(
    #[case] tip: Result<Option<String>, ReadError>,
    #[case] want: &[&str],
) {
    let gh = |_: &[&str]| {
        Ok(
            json!({"data": {"repository": {"object": {"statusCheckRollup": {"contexts": {
                "pageInfo": {"hasNextPage": false},
                "nodes": [{"context": "lint", "state": "ERROR"}],
            }}}}}})
            .to_string(),
        )
    };
    let tree = Said {
        conflicts: Ok(false),
        tip,
    };

    let found = branch_blockers(reads(&gh, &tree), &at(), "o/r", "feat", Some("main"));

    assert_eq!(found, want);
}

#[test]
fn threads_past_the_first_page_are_read() {
    let gh = |args: &[&str]| {
        let page = if args.contains(&"after=next") {
            json!({"pageInfo": {"hasNextPage": false}, "nodes": [{"isResolved": false}]})
        } else {
            json!({
                "pageInfo": {"hasNextPage": true, "endCursor": "next"},
                "nodes": [{"isResolved": true}],
            })
        };

        Ok(json!({"data": {"repository": {"pullRequest": {"reviewThreads": page}}}}).to_string())
    };

    let found = pr_blockers(reads(&gh, &CLEAN), Some(&at()), &pr(&json!({})));

    assert_eq!(found, ["1 unresolved review thread(s)"]);
}

fn run(dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .output()
        .unwrap();

    assert!(done.status.success(), "git {args:?}");
}

fn commit(dir: &Path, file: &str, body: &str) {
    std::fs::write(dir.join(file), body).unwrap();
    run(dir, &["add", "-A"]);
    run(dir, &["commit", "-qm", body]);
}

/// A clone on `feat`, and an origin whose `main` moved after the clone was made.
fn moved_base(file: &str) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let origin = root.path().join("origin");
    let clone = root.path().join("clone");
    std::fs::create_dir_all(&origin).unwrap();
    run(&origin, &["init", "-qb", "main"]);
    commit(&origin, "a", "one");
    run(root.path(), &["clone", "-q", "origin", "clone"]);
    run(&clone, &["checkout", "-qb", "feat"]);
    commit(&clone, "a", "ours");
    commit(&origin, file, "theirs");

    (root, clone)
}

#[rstest]
#[case::same_file("a", true)]
#[case::other_file("b", false)]
fn the_merge_is_tested_against_the_base_origin_has_now(#[case] file: &str, #[case] want: bool) {
    let (_root, clone) = moved_base(file);

    assert_eq!(
        GitTree.conflicts(&clone, Some("origin"), "main", "HEAD"),
        Ok(want)
    );
}
