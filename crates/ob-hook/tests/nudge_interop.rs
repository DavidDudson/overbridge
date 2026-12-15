//! The TypeScript hook (`bun src/cli.ts hook`) and this binary share the nudge files: a search one records is seen by the other, and a REPL chain both advance gives
//! its advice exactly once. `OB_HOOK_INTEROP=skip` skips it where `bun` is not installed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;

use serde_json::{Value, json};

#[derive(Clone, Copy)]
enum Side {
    Rust,
    TypeScript,
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_path_buf()
}

fn skip() -> bool {
    std::env::var("OB_HOOK_INTEROP").is_ok_and(|v| v == "skip")
}

/// Run one hook payload on `side` in `root` and return what it printed.
fn hook(side: Side, root: &Path, payload: &Value) -> String {
    let mut command = match side {
        Side::Rust => Command::new(env!("CARGO_BIN_EXE_ob-hook")),
        Side::TypeScript => {
            let mut c = Command::new("bun");

            c.args(["src/cli.ts", "hook"]).current_dir(repo());
            c
        }
    };
    let mut child = command
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .env(
            "OVERBRIDGE_TS",
            format!("bun {}/src/cli.ts", repo().display()),
        )
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("bun is required for this test (set OB_HOOK_INTEROP=skip to skip)");

    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();

    String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
}

fn fresh() -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();

    // a fresh top cache, so neither hook starts a refresh
    fs::create_dir_all(root.join(".overbridge/top")).unwrap();
    fs::write(root.join(".overbridge/top/ws1.json"), "{}").unwrap();

    (dir, root)
}

fn bash_done(command: &str, stdout: &str, id: &str) -> Value {
    json!({"hook_event_name": "PostToolUse", "tool_name": "Bash", "tool_input": {"command": command},
        "tool_response": {"stdout": stdout}, "tool_use_id": id, "cwd": "/w/ws1/app", "session_id": "s1"})
}

fn context(printed: &str) -> String {
    let v: Value = serde_json::from_str(printed).unwrap_or(Value::Null);

    v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

#[test]
fn a_search_one_hook_records_is_seen_by_the_other() {
    if skip() {
        return;
    }

    for (writer, reader) in [
        (Side::Rust, Side::TypeScript),
        (Side::TypeScript, Side::Rust),
    ] {
        let (_dir, root) = fresh();

        hook(
            writer,
            &root,
            &bash_done("rg -n foo src/a.ts", "src/a.ts:1:foo\n", "t1"),
        );

        let advice = context(&hook(
            reader,
            &root,
            &bash_done("sed -n '1,30p' src/a.ts", "", "t2"),
        ));

        assert!(
            advice.contains("right after a search of it"),
            "advice was {advice:?}"
        );
    }
}

#[test]
fn a_repl_chain_both_hooks_advance_advises_once() {
    if skip() {
        return;
    }

    let (_dir, root) = fresh();
    let repl = json!({"hook_event_name": "PreToolUse", "tool_name": "REPL", "tool_use_id": "r1", "cwd": "/w/ws1/app", "session_id": "s1"});

    hook(Side::Rust, &root, &repl);

    let advised: usize = thread::scope(|s| {
        let calls = |side: Side, from: usize| {
            let root = &root;

            s.spawn(move || {
                (from..from + 20)
                    .filter(|i| {
                        context(&hook(side, root, &bash_done("ls", "", &format!("b{i}"))))
                            .contains("30 Bash calls")
                    })
                    .count()
            })
        };
        let rust = calls(Side::Rust, 0);
        let ts = calls(Side::TypeScript, 100);

        rust.join().unwrap() + ts.join().unwrap()
    });

    assert_eq!(advised, 1, "exactly one hook gives the advice");
}
