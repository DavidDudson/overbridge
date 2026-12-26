//! `review post|approve` with a scripted `gh` against `tests/golden/review-post.json`.
//!
//! Twenty runs over one state file and one held file each, comparing `gh` calls (args and stdin), output and
//! the state file after.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use ob_cli::Env;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

use super::post::{Sent, run};
use super::run_as;
use crate::{Exit, Io};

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
    let env = Env {
        cwd: root.clone(),
        root,
        name: Some("rv1".to_owned()),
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
        &gh,
    );

    Played {
        exit,
        out: String::from_utf8(out).expect("utf8"),
        err: String::from_utf8(err).expect("utf8"),
        calls: calls.into_inner(),
        state: std::fs::read_to_string(meta.join("state.json")).expect("state"),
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
    };

    for word in ["post", "approve"] {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut io = Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        };

        assert_eq!(
            run_as(&env, &[word], &mut io, &|| true),
            Exit::Code(1),
            "{word}"
        );
        assert_eq!(out, Vec::<u8>::new(), "{word}");
    }
}
