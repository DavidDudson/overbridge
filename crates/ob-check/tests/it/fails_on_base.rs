//! `fails-on-base` over a real repo: the runner is a shell script that reads the source file.

use std::path::Path;
use std::process::Command;

use ob_check::run_fails_on_base;
use ob_env::Env;
use pretty_assertions::assert_eq;
use rstest::rstest;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");

    String::from_utf8(out.stdout).unwrap()
}

/// A branch whose fix turns `src.ts` from `bug` into `fixed` and adds `a.spec.ts`.
#[rstest]
#[case::proven(
    "test -d node_modules/dep && grep -q fixed src.ts || { echo '1 fail'; exit 1; }",
    0
)]
#[case::passes_on_base("true", 1)]
#[case::breaks_on_base("grep -q fixed src.ts || { echo 'Cannot find module'; exit 1; }", 1)]
#[case::fails_on_branch("echo '1 fail'; exit 1", 1)]
fn judges_the_spec_and_leaves_the_worktree(#[case] script: &str, #[case] code: i32) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap().join("ws/app");
    std::fs::create_dir_all(&dir).unwrap();
    git(&dir, &["init", "--quiet"]);
    std::fs::write(dir.join("src.ts"), "bug\n").unwrap();
    std::fs::write(dir.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::create_dir_all(dir.join("node_modules/dep")).unwrap();
    git(&dir, &["add", "."]);
    git(&dir, &["commit", "--quiet", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]).trim().to_owned();
    std::fs::write(dir.join("src.ts"), "fixed\n").unwrap();
    std::fs::write(dir.join("a.spec.ts"), "spec\n").unwrap();
    let before = git(&dir, &["status", "--porcelain"]);
    let env = Env {
        root: root.path().canonicalize().unwrap(),
        cwd: dir.clone(),
        name: Some("ws".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let args: Vec<String> = ["--base", &base, "--", "sh", "-c", script]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();

    assert_eq!(
        run_fails_on_base(&env, &[ob_provider_rust_run::PLANNER], &args),
        code
    );
    assert_eq!(git(&dir, &["status", "--porcelain"]), before);
    assert_eq!(git(&dir, &["worktree", "list"]).lines().count(), 1);
}
