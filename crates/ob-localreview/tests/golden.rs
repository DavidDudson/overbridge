//! Replays `golden/cases.json` over fixture workspaces with real git worktrees.

use std::collections::BTreeMap;
use std::error::Error;
use std::fs;
use std::path::Path;
use std::process::Command;

use ob_localreview::{Env, Reply, run};
use pretty_assertions::assert_eq;
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Default, Deserialize)]
struct Tree {
    commits: Option<u32>,
    dirty: Option<bool>,
    missing: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct Case {
    name: String,
    args: Vec<String>,
    record: Value,
    trees: BTreeMap<String, Tree>,
    code: i32,
    stdout: String,
    stderr: String,
    after: Value,
}

type Res<T> = Result<T, Box<dyn Error>>;

const NOW_MS: u64 = 1_797_000_000_000;

fn git(dir: &Path, words: &[&str]) -> Res<String> {
    let out = Command::new("git")
        .current_dir(dir)
        .args(words)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00Z")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()?;

    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

/// `(key, old, head)` for each worktree.
fn lay_out(root: &Path, case: &Case) -> Res<Vec<(String, String, String)>> {
    let repos = case
        .record
        .get("repos")
        .and_then(Value::as_object)
        .ok_or("a record with no repos")?;
    let mut shas = Vec::new();

    for repo in repos.keys() {
        let key = format!("w/{repo}");
        let tree = case.trees.get(&key);

        if tree.and_then(|found| found.missing) == Some(true) {
            continue;
        }
        let dir = root.join("w").join(repo);
        fs::create_dir_all(&dir)?;
        git(&dir, &["init", "-q", "-b", "main"])?;
        let mut old = String::new();
        let mut head = String::new();

        for at in 1..=tree.and_then(|found| found.commits).unwrap_or(1) {
            git(
                &dir,
                &[
                    "commit",
                    "-q",
                    "--allow-empty",
                    "-m",
                    &format!("{key} {at}"),
                ],
            )?;
            head = git(&dir, &["rev-parse", "HEAD"])?;

            if at == 1 {
                old.clone_from(&head);
            }
        }

        fs::create_dir_all(root.join("gits"))?;
        fs::rename(dir.join(".git"), root.join("gits").join(repo))?;
        fs::write(
            dir.join(".git"),
            format!("gitdir: {}\n", root.join("gits").join(repo).display()),
        )?;

        if tree.and_then(|found| found.dirty) == Some(true) {
            fs::write(dir.join("stray.txt"), "x")?;
        }
        shas.push((key, old, head));
    }

    Ok(shas)
}

fn fill(text: &str, shas: &[(String, String, String)]) -> String {
    shas.iter().fold(text.to_owned(), |acc, (key, old, head)| {
        acc.replace(&format!("$HEAD:{key}"), head)
            .replace(&format!("$OLD:{key}"), old)
    })
}

fn unfill(text: &str, shas: &[(String, String, String)]) -> String {
    shas.iter().fold(text.to_owned(), |acc, (key, old, head)| {
        acc.replace(head, &format!("$HEAD:{key}"))
            .replace(old, &format!("$OLD:{key}"))
    })
}

#[test]
fn every_case_is_what_the_typescript_command_did() -> Res<()> {
    let cases: Vec<Case> = serde_json::from_str(&fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/cases.json"
    ))?)?;

    assert_eq!(
        cases.len(),
        45,
        "a case was added or lost: record the new one from TypeScript"
    );

    for case in cases {
        let dir = tempfile::tempdir()?;
        let meta = dir.path().join(".overbridge");
        fs::create_dir_all(&meta)?;
        let shas = lay_out(dir.path(), &case)?;
        let state = serde_json::json!({"version": 1, "workspaces": {"w": serde_json::from_str::<Value>(&fill(&case.record.to_string(), &shas))?}});
        fs::write(meta.join("state.json"), state.to_string())?;
        let env = Env {
            vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
            root: dir.path(),
            meta: &meta,
            name: None,
            now_ms: NOW_MS,
            alive: |_| false,
        };

        let reply = run(&case.args, &env);

        assert_eq!(
            reply,
            Reply {
                code: case.code,
                stdout: case.stdout.clone(),
                stderr: case.stderr.clone()
            },
            "{}",
            case.name
        );
        let written: Value = serde_json::from_str(&fs::read_to_string(meta.join("state.json"))?)?;
        let mut after = written
            .get("workspaces")
            .and_then(|all| all.get("w"))
            .cloned()
            .ok_or("the record is gone")?;
        let before_at = case
            .record
            .get("localReview")
            .and_then(|mark| mark.get("at"));

        if let Some(Value::String(at)) = after
            .get_mut("localReview")
            .and_then(|mark| mark.get_mut("at"))
            && Some(&Value::String(at.clone())) != before_at
        {
            "<now>".clone_into(at);
        }

        assert_eq!(
            unfill(&after.to_string(), &shas),
            case.after.to_string(),
            "{}: record",
            case.name
        );
    }

    Ok(())
}

#[test]
fn ready_is_refused_where_no_local_review_is_needed() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let meta = dir.path().join(".overbridge");
    fs::create_dir_all(&meta)?;
    let state = r#"{"workspaces":{"w":{"repos":{"app":{"branch":"feat/1-x"}}}}}"#;
    fs::write(meta.join("state.json"), state)?;
    fs::write(meta.join("repo-roles.json"), r#"{"app":"ADMIN"}"#)?;
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: dir.path(),
        meta: &meta,
        name: None,
        now_ms: NOW_MS,
        alive: |_| false,
    };
    let args = ["local-review", "ready", "--summary", "s", "--ws", "w"].map(str::to_owned);

    let reply = run(&args, &env);

    assert_eq!(reply.code, 1);
    assert_eq!(
        reply.stderr,
        "overbridge: w needs no local review. Commit the work and ship it with the ship-pr skill.\n"
    );
    assert_eq!(fs::read_to_string(meta.join("state.json"))?, state);

    Ok(())
}

#[test]
fn status_and_ready_name_why_a_marked_workspace_is_not_listed() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let meta = dir.path().join(".overbridge");
    fs::create_dir_all(&meta)?;
    let tree = dir.path().join("w/app");
    fs::create_dir_all(&tree)?;
    git(&tree, &["init", "-q", "-b", "main"])?;
    git(&tree, &["commit", "-q", "--allow-empty", "-m", "one"])?;
    fs::write(
        meta.join("state.json"),
        r#"{"workspaces":{"w":{"repos":{"app":{"branch":"feat/1-x"}},"iceboxed":{"since":"2026-01-01T00:00:00Z","reason":"paused"}}}}"#,
    )?;
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: dir.path(),
        meta: &meta,
        name: Some("w"),
        now_ms: NOW_MS,
        alive: |_| false,
    };
    let said = |args: &[&str]| {
        run(
            &args.iter().map(|&word| word.to_owned()).collect::<Vec<_>>(),
            &env,
        )
        .stdout
    };

    assert_eq!(
        said(&["local-review", "status"]),
        "w is not listed in the Local review tab: it has no local-review mark. Run local_review_ready.\n"
    );
    assert_eq!(
        said(&["local-review", "ready", "--summary", "s"]),
        "w is marked for local review, but the Local review tab does not list it: it is paused. Thaw it.\n"
    );
    assert_eq!(
        said(&["local-review", "status", "--ws", "w"]),
        "w is not listed in the Local review tab: it is paused. Thaw it.\n"
    );

    fs::write(
        meta.join("state.json"),
        r#"{"workspaces":{"w":{"repos":{"app":{"branch":"feat/1-x"}}}}}"#,
    )?;
    said(&["local-review", "ready", "--summary", "s"]);

    assert_eq!(
        said(&["local-review", "status"]),
        "w is listed in the Local review tab.\n"
    );

    Ok(())
}

#[test]
fn risk_names_a_damaged_claim_pr() -> Res<()> {
    let dir = tempfile::tempdir()?;
    let meta = dir.path().join(".overbridge");
    fs::create_dir_all(&meta)?;
    let state = r#"{"workspaces":{"w":{"repos":{"app":{"branch":"feat/1-x","pr":"7"}},"localReview":{"heads":{"app":"abc"}}}}}"#;
    fs::write(meta.join("state.json"), state)?;
    let env = Env {
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
        root: dir.path(),
        meta: &meta,
        name: None,
        now_ms: NOW_MS,
        alive: |_| false,
    };
    let args = [
        "local-review",
        "risk",
        "--file",
        "a.ts",
        "--why",
        "core",
        "--ws",
        "w",
    ]
    .map(str::to_owned);

    let reply = run(&args, &env);

    assert_eq!(
        reply.stderr,
        "overbridge: state.json: workspaces.w.repos.app.pr is a string, not a PR number\n"
    );
    assert_eq!(fs::read_to_string(meta.join("state.json"))?, state);

    let branch = state.replace(r#""feat/1-x","pr":"7""#, "42");
    fs::write(meta.join("state.json"), &branch)?;

    assert_eq!(
        run(&args, &env).stderr,
        "overbridge: state.json: workspaces.w.repos.app.branch is a number, not a string\n"
    );
    assert_eq!(fs::read_to_string(meta.join("state.json"))?, branch);

    Ok(())
}
