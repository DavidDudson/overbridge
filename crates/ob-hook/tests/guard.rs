//! `ob-hook guard` as a process: the exit code, what it says, and the files it leaves; agy answers in its own shape and the kill switch never unchecks a call.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

struct World {
    dir: tempfile::TempDir,
    root: PathBuf,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");

        fs::create_dir_all(root.join(".overbridge/top")).unwrap();
        fs::create_dir_all(root.join("ws1/app")).unwrap();
        fs::write(root.join(".overbridge/top/ws1.json"), "{}").unwrap();
        fs::write(
            root.join(".overbridge/state.json"),
            json!({ "workspaces": { "ws1": { "repos": { "app": {} } } } }).to_string(),
        )
        .unwrap();
        fs::write(root.join("config.yml"), "version: 1\n").unwrap();

        Self {
            dir,
            root: fs::canonicalize(root).unwrap(),
        }
    }

    fn call(
        &self,
        args: &[&str],
        input: &Value,
        env: &[(&str, &str)],
    ) -> assert_cmd::assert::Assert {
        let mut cmd = Command::cargo_bin("ob-hook").unwrap();

        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.dir.path())
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_NAME", "ws1")
            .env("OVERBRIDGE_NO_SERVER", "1")
            .env("OVERBRIDGE_NO_GUARD_CACHE", "1")
            .env("OVERBRIDGE_TS", self.fake_ts())
            .env("OUT", self.dir.path())
            .arg("guard")
            .args(args)
            .write_stdin(input.to_string());

        for (k, v) in env {
            cmd.env(k, v);
        }

        cmd.assert()
    }

    fn fake_ts(&self) -> PathBuf {
        let script = self.dir.path().join("ts.sh");

        fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$OUT/ts-args\"\ncat > /dev/null\n",
        )
        .unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

        script
    }

    fn lines(&self, rel: &str) -> Vec<Value> {
        fs::read_to_string(self.root.join(".overbridge").join(rel)).map_or_else(
            |_| Vec::new(),
            |t| {
                t.lines()
                    .map(|l| serde_json::from_str(l).unwrap())
                    .collect()
            },
        )
    }
}

fn read(path: &Path, tool: &str) -> Value {
    json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "cwd": path.join("ws1/app"), "tool_input": { "file_path": path.join("ws1/app/a.ts") } })
}

#[test]
fn a_read_inside_the_workspace_is_allowed_and_recorded() {
    let w = World::new();

    w.call(&["--record"], &read(&w.root, "Read"), &[])
        .success()
        .stdout("")
        .stderr("");

    let history = w.lines("history/ws1.jsonl");
    let timing = w.lines("hook-timing/ws1.jsonl");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["tool"], "Read");
    assert_eq!(timing.len(), 1);
    assert_eq!(timing[0]["hook"], "guard");
    assert_eq!(timing[0]["outcome"], "ok");
    assert_eq!(timing[0]["impl"], "rust");
}

#[test]
fn a_read_outside_is_blocked_with_the_reason_and_counted_as_a_denial() {
    let w = World::new();
    let mut input = read(&w.root, "Read");

    let foreign = w.root.join("ws2/a.ts");

    input["tool_input"] = json!({ "file_path": foreign });

    w.call(&["--record"], &input, &[]).code(2).stderr(format!(
        "overbridge guard: {} is outside workspace ws1; only {} is accessible\n",
        foreign.display(),
        w.root.join("ws1").display()
    ));

    let history = w.lines("history/ws1.jsonl");
    let denial = history.iter().find(|r| r["kind"] == "denial").unwrap();

    assert_eq!(denial["source"], "guard");
    assert_eq!(denial["rule"], "guard:path-is-outside-workspace-ws1-only");
    assert_eq!(w.lines("hook-timing/ws1.jsonl")[0]["outcome"], "block");
}

#[test]
fn a_bash_call_the_rules_refuse_is_blocked() {
    let w = World::new();
    let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": w.root.join("ws1/app"), "tool_input": { "command": format!("ls {}", w.root.join("ws2").display()) } });

    w.call(&[], &input, &[]).code(2);
}

#[test]
fn the_orchestrator_may_read_but_not_run_arbitrary_commands() {
    let w = World::new();
    let bash = |command: &str| json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": w.root, "tool_input": { "command": command } });
    let tab = [("OVERBRIDGE_TAB", "@root"), ("OVERBRIDGE_NAME", "")];

    w.call(&[], &bash("git status"), &tab).success();
    w.call(&[], &bash("rm -rf x"), &tab).code(2);
}

#[test]
fn an_unreadable_config_blocks_every_call() {
    let w = World::new();

    fs::write(w.root.join("config.yml"), "version: [unclosed\n").unwrap();

    let stderr = w
        .call(&[], &read(&w.root, "Read"), &[])
        .code(2)
        .get_output()
        .stderr
        .clone();

    assert!(
        String::from_utf8_lossy(&stderr)
            .starts_with("overbridge guard: internal error, blocking to be safe"),
        "{}",
        String::from_utf8_lossy(&stderr)
    );
}

#[test]
fn a_missing_home_blocks_the_call() {
    let w = World::new();
    let mut cmd = Command::cargo_bin("ob-hook").unwrap();

    cmd.env_clear()
        .env("OVERBRIDGE_ROOT", &w.root)
        .env("OVERBRIDGE_NAME", "ws1")
        .arg("guard")
        .write_stdin(read(&w.root, "Read").to_string())
        .assert()
        .code(2);
}

#[test]
fn the_orchestrator_removal_of_an_unmarked_workspace_gets_no_allow() {
    let w = World::new();
    let rm = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": w.root, "tool_input": { "command": "overbridge rm ws1" } });
    let tab = [("OVERBRIDGE_TAB", "@root"), ("OVERBRIDGE_NAME", "")];
    let out = w.call(&[], &rm, &tab).get_output().stdout.clone();

    assert!(
        !String::from_utf8_lossy(&out).contains("permissionDecision"),
        "{}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn a_payload_that_is_not_json_is_blocked() {
    let w = World::new();
    let mut cmd = Command::cargo_bin("ob-hook").unwrap();

    cmd.env_clear()
        .env("HOME", w.dir.path())
        .env("OVERBRIDGE_ROOT", &w.root)
        .arg("guard")
        .write_stdin("nope")
        .assert()
        .code(2);
}

fn agy_call(path: &Path, name: &str, args: &Value) -> Value {
    json!({ "hookEventName": "PreToolUse", "conversationId": "c1", "cwd": path.join("ws1/app"), "toolCall": { "id": "t1", "name": name, "args": args } })
}

#[test]
fn agy_allows_by_saying_nothing_and_still_records_the_call() {
    let w = World::new();
    let input = agy_call(
        &w.root,
        "read_file",
        &json!({ "AbsolutePath": w.root.join("ws1/app/a.ts") }),
    );

    w.call(&["--agy"], &input, &[])
        .success()
        .stdout("")
        .stderr("");

    let history = w.lines("history/ws1.jsonl");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["tool"], "Read");
}

#[test]
fn agy_denies_with_its_json_and_exit_zero() {
    let w = World::new();
    let foreign = w.root.join("ws2/a.ts");
    let outside = agy_call(&w.root, "read_file", &json!({ "AbsolutePath": foreign }));
    let reason = format!(
        "overbridge guard: {} is outside workspace ws1; only {} is accessible",
        foreign.display(),
        w.root.join("ws1").display()
    );

    w.call(&["--agy"], &outside, &[]).success().stdout(format!(
        "{}\n",
        json!({ "decision": "deny", "reason": reason })
    ));
    assert_eq!(
        w.lines("history/ws1.jsonl")
            .iter()
            .filter(|r| r["kind"] == "denial")
            .count(),
        1
    );
}

#[rstest]
#[case::agents_config("run_command", json!({ "CommandLine": "cat .agents/hooks.json" }), "workspace .agents config is managed by overbridge")]
#[case::script_agents("run_workflow", json!({ "Script": "touch .agents/x" }), "workspace .agents config is managed by overbridge")]
#[case::no_command("run_command", json!({}), "agy's run_command call has no CommandLine, so overbridge cannot check it")]
#[case::no_path("read_file", json!({ "Other": 1 }), "agy's read_file call names no path overbridge can find, so it cannot check it")]
fn agy_calls_it_cannot_allow_are_denied(
    #[case] tool: &str,
    #[case] args: Value,
    #[case] reason: &str,
) {
    let w = World::new();
    let want = format!(
        "{}\n",
        json!({ "decision": "deny", "reason": format!("overbridge guard: {reason}") })
    );

    w.call(&["--agy"], &agy_call(&w.root, tool, &args), &[])
        .success()
        .stdout(want);
}

#[test]
fn the_kill_switch_never_unchecks_a_call() {
    let w = World::new();
    let mut input = read(&w.root, "Read");

    input["tool_input"] = json!({ "file_path": w.root.join("ws2/a.ts") });

    w.call(&["--record"], &input, &[("OVERBRIDGE_NO_RUST", "1")])
        .code(2);
}
