//! `check --pre-commit` end to end: a repo whose hook an agent's commit skips, and the replacement run in its place.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use crate::flow::Flow as _;
use crate::support::Fixture;
use ob_check::Exit;
use pretty_assertions::assert_eq;

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

/// A repo with a pre-commit hook in `hooks/`, committed, and `pre-commit.run` set to `run`.
fn with_hook(run: &str) -> Fixture {
    let file = Fixture::new(&format!("pre-commit:\n  run: {run:?}\n"));
    let app = file.root().join("cq").join("app");
    let hook = app.join("hooks").join("pre-commit");

    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
    git(&app, &["config", "core.hooksPath", "hooks"]);
    git(&app, &["add", "-A"]);
    git(&app, &["commit", "-q", "--no-verify", "-m", "hook"]);

    file
}

fn counter(file: &Fixture, body: &str) -> String {
    let count = file.root().join("scripts").join("pc.count");

    file.script(
        "pc.sh",
        &format!("echo ran >> {}\n{body}\n", count.display()),
    );

    "sh ../../scripts/pc.sh".to_owned()
}

#[test]
fn a_repo_with_no_hook_has_nothing_to_run() {
    let file = Fixture::new("");
    let res = file.check(&["--pre-commit"]);

    assert_eq!(res.exit, Exit::Code(0));
    assert!(res.said("nothing to run"));
}

#[test]
fn a_run_that_is_not_one_command_is_refused() {
    let file = with_hook("true && true");
    let res = file.check(&["--pre-commit", "--base", "HEAD"]);

    assert_eq!(res.exit, Exit::Code(1));
    assert!(res.said("is not one simple command"));
}

#[test]
fn a_pass_on_the_same_tree_and_base_is_not_run_again_until_forced_or_changed() {
    let file = with_hook("true");
    let script = counter(&file, "exit 0");
    let file = {
        let app = file.root().join("cq").join("app");
        std::fs::write(app.join("overbridge.yml"), format!("check-queue:\n  max-load-percent: 100000\n  max-cpu-percent: 100000\n  skip-queue-seconds: 0\npre-commit:\n  run: {script:?}\n")).unwrap();
        git(&app, &["commit", "-q", "--no-verify", "-am", "run"]);
        file
    };
    let first = file.check(&["--pre-commit", "--base", "HEAD"]);
    let again = file.check(&["--pre-commit", "--base", "HEAD"]);
    let forced = file.check(&["--pre-commit", "--base", "HEAD", "--force"]);

    assert_eq!(first.exit, Exit::Code(0));
    assert_eq!(again.exit, Exit::Code(0));
    assert!(again.said("already passed on this tree and base"));
    assert_eq!(forced.exit, Exit::Code(0));
    assert_eq!(file.runs("pc.count"), 2);

    std::fs::write(file.root().join("cq").join("app").join("new.txt"), "x").unwrap();
    file.check(&["--pre-commit", "--base", "HEAD"]);

    assert_eq!(file.runs("pc.count"), 3);
}

#[test]
fn tools_that_change_files_are_told_to_commit_them() {
    let file = with_hook("touch formatted.txt");
    let res = file.check(&["--pre-commit", "--base", "HEAD"]);

    assert_eq!(res.exit, Exit::Code(0));
    assert!(res.said("the tools changed files; commit them"));
}

#[test]
fn an_agent_run_is_left_to_typescript() {
    let file = with_hook("true").with_var("CLAUDECODE", "1");
    let res = file.check(&["--pre-commit"]);

    assert_eq!(res.exit, Exit::Fallback);
    assert_eq!(res.log.len(), 0);
}
