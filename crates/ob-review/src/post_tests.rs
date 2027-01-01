//! `review post|approve` with a scripted `gh` against `tests/golden/review-post.json`.
//!
//! Twenty runs over one state file and one held file each, comparing `gh` calls (args and stdin), output and
//! the state file after.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use ob_env::Env;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::post::{Sent, run};
use super::run_as;
use ob_cmd::{Exit, Io};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/review-post.json");

    serde_json::from_str(&std::fs::read_to_string(path).expect("golden")).expect("json")
}

fn sent_of(reply: &Value, stdout: &str) -> Sent {
    Sent {
        ok: reply["ok"].as_bool().expect("ok"),
        stdout: reply["stdout"].as_str().unwrap_or(stdout).to_owned(),
        stderr: reply["stderr"].as_str().unwrap_or_default().to_owned(),
    }
}

fn flags_of(case: &Value) -> Vec<&'static str> {
    [
        ("requestChanges", "--request-changes"),
        ("withComments", "--with-comments"),
        ("dryRun", "--dry-run"),
        ("force", "--force"),
    ]
    .into_iter()
    .filter(|(key, _)| case["flags"][key] == true)
    .map(|(_, flag)| flag)
    .collect()
}

struct Played {
    exit: Exit,
    out: String,
    err: String,
    calls: Vec<Value>,
    state: String,
    findings: String,
}

/// Run one golden case with a `gh` that answers as the case says.
fn play(case: &Value) -> Played {
    play_with(case, &[])
}

fn play_with(case: &Value, extra: &[&'static str]) -> Played {
    let dir = tempfile::tempdir().expect("temp dir");
    let root: PathBuf = dir.path().canonicalize().expect("canonical");
    let meta = root.join(".overbridge");

    std::fs::create_dir_all(meta.join("review-held")).expect("meta");
    std::fs::write(
        meta.join("state.json"),
        case["stateBefore"].as_str().expect("state"),
    )
    .expect("state");

    if let Some(held) = case["held"].as_str() {
        std::fs::write(meta.join("review-held/rv1.json"), held).expect("held");
    }
    if let Some(drafts) = case["drafts"].as_str() {
        std::fs::create_dir_all(meta.join("review-drafts")).expect("folder");
        std::fs::write(meta.join("review-drafts/rv1.json"), drafts).expect("drafts");
    }
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("rv1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let calls = RefCell::new(Vec::new());
    let posts = Cell::new(0_usize);
    let gh = |args: &[&str], input: Option<&str>| {
        calls
            .borrow_mut()
            .push(json!({"args": args, "input": input}));

        if args.first() == Some(&"pr") {
            let head = &case["script"]["head"];

            return if head.is_null() {
                Sent {
                    ok: true,
                    stdout: "abc123\n".to_owned(),
                    stderr: String::new(),
                }
            } else {
                sent_of(head, "")
            };
        }
        let scripted = case["script"]["posts"]
            .as_array()
            .and_then(|all| all.get(posts.get()));

        posts.set(posts.get().saturating_add(1));

        scripted.map_or_else(
            || Sent {
                ok: true,
                stdout: "{}".to_owned(),
                stderr: String::new(),
            },
            |reply| sent_of(reply, ""),
        )
    };
    let mut args = flags_of(case);
    args.sort_unstable();
    args.extend_from_slice(extra);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        &env,
        case["sub"] == "approve",
        &args,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
        (&gh, ob_provider_github_run::FORGE),
    );

    Played {
        exit,
        out: String::from_utf8(out).expect("utf8"),
        err: String::from_utf8(err).expect("utf8"),
        calls: calls.into_inner(),
        state: std::fs::read_to_string(meta.join("state.json")).expect("state"),
        findings: std::fs::read_to_string(meta.join("findings/rv1.jsonl")).unwrap_or_default(),
    }
}

#[test]
fn every_recorded_post_calls_gh_and_prints_what_typescript_did() {
    let golden = golden();

    for case in golden["cases"].as_array().expect("cases") {
        let name = case["name"].as_str().expect("name");
        let played = play(case);
        let said = case["out"].as_str().expect("out");

        assert_eq!(Value::Array(played.calls), case["calls"], "{name} calls");

        let (exit, said_out) = if case["ok"] == true {
            (Exit::Code(0), format!("{said}\n"))
        } else if said.starts_with("the review may not have been sent") {
            assert_eq!(played.err, format!("overbridge: {said}\n"), "{name} err");
            (Exit::Code(1), String::new())
        } else {
            (Exit::Code(1), String::new())
        };

        assert_eq!((played.exit, played.out), (exit, said_out), "{name}");
        assert_eq!(
            Some(played.state.as_str()),
            case["stateAfter"].as_str(),
            "{name} state"
        );
    }
}

/// A viewer with their own pending review: the plain post is refused and the held comments join it.
/// Gives the exit and the GraphQL operations asked for, in order.
fn play_pending(add: Option<&Value>, submit: &Value) -> (Exit, Vec<&'static str>, String) {
    let golden = golden();
    let mut case = golden["cases"][0].clone();
    let mut held: Value = serde_json::from_str(case["held"].as_str().expect("held")).expect("json");
    held["findings"]
        .as_array_mut()
        .expect("findings")
        .truncate(1);
    case["held"] = json!(held.to_string());
    case["script"]["posts"] = json!([
        { "ok": false, "stderr": "User can only have one pending review per pull request" },
        { "ok": true, "stdout": json!({ "data": { "repository": { "pullRequest": {
            "id": "P1",
            "reviews": { "nodes": [{ "id": "R1", "comments": { "totalCount": 1, "nodes": [
                { "path": "src/theirs.ts", "body": "from the web", "originalLine": 9, "originalCommit": { "oid": "def456" } },
            ] } }] },
        } } } }).to_string() },
        { "ok": true, "stdout": json!({ "data": { "addPullRequestReviewThread": {
            "thread": { "comments": { "nodes": [{ "id": "C1" }] } },
        } } }).to_string() },
        submit,
    ]);
    if let Some(add) = add {
        case["script"]["posts"][2] = add.clone();
    }
    let found = case["script"]["posts"][1].clone();
    case["script"]["posts"]
        .as_array_mut()
        .expect("posts")
        .push(found);
    let played = play(&case);
    let operations = played
        .calls
        .iter()
        .filter_map(|call| serde_json::from_str::<Value>(call["input"].as_str()?).ok())
        .filter_map(|body| {
            let query = body["query"].as_str()?;

            [
                "reviews(states:PENDING",
                "addPullRequestReviewThread",
                "submitPullRequestReview",
                "deletePullRequestReviewComment",
            ]
            .into_iter()
            .find(|name| query.contains(name))
        })
        .collect();

    (played.exit, operations, played.findings)
}

#[test]
fn held_comments_join_the_pending_review_and_are_taken_back_when_the_submit_fails() {
    let sent = play_pending(None, &json!({ "ok": true, "stdout": "{}" }));
    let failed = play_pending(
        None,
        &json!({
            "ok": false,
            "stdout": json!({ "errors": [{ "message": "no" }] }).to_string(),
        }),
    );
    let joined = vec![
        "reviews(states:PENDING",
        "addPullRequestReviewThread",
        "submitPullRequestReview",
    ];
    let mut withdrawn = joined.clone();
    withdrawn.extend(["reviews(states:PENDING", "deletePullRequestReviewComment"]);

    assert!(sent.2.contains("from the web"), "{}", sent.2);
    assert_eq!((sent.0, sent.1), (Exit::Code(0), joined));
    let limited = play_pending(
        None,
        &json!({
            "ok": false,
            "stdout": json!({ "message": "API rate limit exceeded" }).to_string(),
        }),
    );
    let add_lost = play_pending(
        Some(&json!({ "ok": false, "stderr": "timed out" })),
        &json!({ "ok": true, "stdout": "{}" }),
    );

    assert_eq!((failed.0, failed.1), (Exit::Code(1), withdrawn.clone()));
    assert_eq!((limited.0, limited.1), (Exit::Code(1), withdrawn));
    assert_eq!(
        (add_lost.0, add_lost.1),
        (
            Exit::Code(1),
            vec!["reviews(states:PENDING", "addPullRequestReviewThread"]
        )
    );
}

#[test]
fn a_sent_draft_comment_is_kept_as_a_human_finding() {
    let golden = golden();
    let mut case = golden["cases"][0].clone();
    case["drafts"] = json!({ "slug": "o/r", "pr": 7, "drafts": [
        { "id": 1, "file": "src/mine.ts", "line": 4, "head": "abc123", "body": "rename this" },
    ] })
    .to_string()
    .into();

    let played = play(&case);

    assert_eq!(played.exit, Exit::Code(0), "{}", played.err);
    let finding: Value = serde_json::from_str(played.findings.trim()).expect("one finding");
    assert_eq!(
        (&finding["source"], &finding["file"], &finding["line"]),
        (&json!("human"), &json!("src/mine.ts"), &json!(4))
    );
}

#[test]
fn a_hold_other_than_the_one_read_is_not_sent() {
    let golden = golden();
    let case = &golden["cases"][0];

    let stale = play_with(case, &["--at", "2025-01-01T00:00:00.000Z"]);
    let read = play_with(case, &["--at", "2026-01-01T00:00:00.000Z"]);

    assert_eq!((stale.exit, stale.calls.len()), (Exit::Code(1), 0));
    assert!(
        stale.err.contains("refreshed since you read it"),
        "{}",
        stale.err
    );
    assert_eq!(read.exit, Exit::Code(0));
}

#[test]
fn under_an_agent_post_and_approve_are_left_to_typescript_which_refuses_them() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path().canonicalize().expect("canonical");
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("rv1".to_owned()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    for word in ["post", "approve"] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(
            run_as(
                &env,
                (
                    ob_provider::registry![],
                    crate::testkit::REVIEWERS,
                    ob_provider_github_run::FORGE
                ),
                &[word],
                &mut io,
                &|| true
            ),
            Exit::Code(1),
            "{word}"
        );
        assert_eq!(out, Vec::<u8>::new(), "{word}");
    }
}
