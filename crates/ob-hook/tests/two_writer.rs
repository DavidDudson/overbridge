//! The TypeScript hook (`tools/hook-hammer.ts`, the real `recordHook`) and this binary record into one root at once: no history
//! line is lost or torn, every call mark is cleared, and the state files stay whole JSON.
//! `OB_HOOK_INTEROP=skip` skips it where `bun` is not installed.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::thread;

use pretty_assertions::assert_eq;
use serde_json::Value;

const CALLS: usize = 120;

fn payload(event: &str, i: usize) -> String {
    let mut v = serde_json::json!({
        "hook_event_name": event, "tool_name": "Bash", "tool_input": {"command": "ls"},
        "tool_use_id": format!("rs-{i}"), "cwd": "/w/ws1/app", "session_id": "s1"
    });

    if event == "PostToolUse" {
        v["tool_response"] = serde_json::json!({"stdout": "a\nb\n"});
    }

    v.to_string()
}

fn rust_writer(root: &Path) {
    for i in 0..CALLS {
        for event in ["PreToolUse", "PostToolUse"] {
            let mut child = Command::new(env!("CARGO_BIN_EXE_ob-hook"))
                .env("OVERBRIDGE_ROOT", root)
                .env("OVERBRIDGE_NAME", "ws1")
                .env("OVERBRIDGE_NO_SERVER", "1")
                .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();

            child
                .stdin
                .take()
                .unwrap()
                .write_all(payload(event, i).as_bytes())
                .unwrap();
            assert!(
                child.wait().unwrap().success(),
                "ob-hook exited with a failure"
            );
        }
    }
}

#[test]
fn both_hooks_record_into_one_root_without_losing_or_tearing_anything() {
    if std::env::var("OB_HOOK_INTEROP").is_ok_and(|v| v == "skip") {
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let root = fs::canonicalize(dir.path()).unwrap();
    let meta = root.join(".overbridge");

    // a fresh top cache, so neither hook starts a refresh
    fs::create_dir_all(meta.join("top")).unwrap();
    fs::write(meta.join("top/ws1.json"), "{}").unwrap();

    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap();
    let mut bun = Command::new("bun")
        .args(["tools/hook-hammer.ts", &CALLS.to_string()])
        .current_dir(repo)
        .env("OVERBRIDGE_ROOT", &root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .spawn()
        .expect("bun is required for this test (set OB_HOOK_INTEROP=skip to skip)");

    thread::scope(|s| s.spawn(|| rust_writer(&root)).join().unwrap());
    assert!(
        bun.wait().unwrap().success(),
        "the TypeScript writer failed"
    );

    let text = fs::read_to_string(meta.join("history/ws1.jsonl")).unwrap();
    let mut seen: Vec<(String, String)> = text
        .lines()
        .map(|l| {
            let v: Value =
                serde_json::from_str(l).unwrap_or_else(|e| panic!("torn line {l:?}: {e}"));

            (
                v["event"].as_str().unwrap().to_owned(),
                v["id"].as_str().unwrap().to_owned(),
            )
        })
        .collect();

    seen.sort();

    let mut want: Vec<(String, String)> = ["rs", "ts"]
        .iter()
        .flat_map(|w| {
            (0..CALLS).flat_map(move |i| {
                ["PostToolUse", "PreToolUse"].map(|e| (e.to_owned(), format!("{w}-{i}")))
            })
        })
        .collect();

    want.sort();
    assert_eq!(seen, want, "every record of both hooks, once");

    serde_json::from_slice::<Value>(&fs::read(meta.join("agent/ws1.json")).unwrap())
        .unwrap_or_else(|e| panic!("the state file is not whole: {e}"));

    let marks: Vec<_> = fs::read_dir(meta.join("agent/ws1.tooling")).map_or_else(
        |_| Vec::new(),
        |d| d.flatten().map(|e| e.file_name()).collect(),
    );

    assert!(marks.is_empty(), "calls still marked running: {marks:?}");
}
