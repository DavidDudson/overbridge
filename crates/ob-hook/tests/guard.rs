//! `ob-hook guard` as a process: the exit code, what it says, and the files it leaves.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::{Value, json};

struct World {
    dir: tempfile::TempDir,
    root: PathBuf,
    ts: PathBuf,
}

impl World {
    fn new() -> io::Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("root");
        let ts = dir.path().join("ts.sh");

        fs::create_dir_all(root.join(".overbridge/top-refresh"))?;
        fs::create_dir_all(root.join("ws1/app"))?;
        fs::write(root.join(".overbridge/top-refresh/ws1"), "")?;
        fs::write(
            root.join(".overbridge/state.json"),
            json!({ "workspaces": { "ws1": { "repos": { "app": {} } } } }).to_string(),
        )?;
        fs::write(root.join("config.yml"), "version: 1\n")?;
        fs::write(
            &ts,
            "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$OUT/ts-args\"\ncat > /dev/null\n",
        )?;
        fs::set_permissions(&ts, fs::Permissions::from_mode(0o755))?;

        Ok(Self {
            dir,
            root: fs::canonicalize(root)?,
            ts,
        })
    }

    fn call(
        &self,
        args: &[&str],
        input: &Value,
        env: &[(&str, &str)],
    ) -> assert_cmd::assert::Assert {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_ob-hook"));

        cmd.env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.dir.path())
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_NAME", "ws1")
            .env("OVERBRIDGE_NO_SERVER", "1")
            .env("OVERBRIDGE_SELF", &self.ts)
            .env("OUT", self.dir.path())
            .arg("guard")
            .args(args)
            .write_stdin(input.to_string());

        for (key, value) in env {
            cmd.env(key, value);
        }

        cmd.assert()
    }

    fn lines(&self, rel: &str) -> Vec<Value> {
        fs::read_to_string(self.root.join(".overbridge").join(rel)).map_or_else(
            |_| Vec::new(),
            |ticket| {
                ticket
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap_or(Value::Null))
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
    let ws = World::new().unwrap();

    ws.call(&["--record"], &read(&ws.root, "Read"), &[])
        .success()
        .stdout("")
        .stderr("");

    let history = ws.lines("history/ws1.jsonl");
    let timing = ws.lines("hook-timing/ws1.jsonl");

    assert_eq!(history.len(), 1);
    assert_eq!(history[0]["tool"], "Read");
    assert_eq!(timing.len(), 1);
    assert_eq!(timing[0]["hook"], "guard");
    assert_eq!(timing[0]["outcome"], "ok");
    assert_eq!(timing[0]["impl"], "rust");
}

#[test]
fn a_refused_call_is_not_left_open() {
    let ws = World::new().unwrap();
    let mut input = read(&ws.root, "Read");

    input["tool_use_id"] = json!("t1");
    input["tool_input"] = json!({ "file_path": ws.root.join("ws2/a.ts") });
    ws.call(&["--record"], &input, &[]).code(2);

    assert!(!ws.root.join(".overbridge/agent/ws1.calls/t1").exists());
    assert_eq!(ws.lines("agent/ws1.json")[0].get("action"), None);
}

#[test]
fn a_read_outside_is_blocked_with_the_reason_and_counted_as_a_denial() {
    let ws = World::new().unwrap();
    let mut input = read(&ws.root, "Read");

    let foreign = ws.root.join("ws2/a.ts");

    input["tool_input"] = json!({ "file_path": foreign });

    ws.call(&["--record"], &input, &[]).code(2).stderr(format!(
        "overbridge guard: {} is outside workspace ws1. Only {} is accessible\n",
        foreign.display(),
        ws.root.join("ws1").display()
    ));

    let history = ws.lines("history/ws1.jsonl");
    let denial = history
        .iter()
        .find(|result| result["kind"] == "denial")
        .unwrap();

    assert_eq!(denial["source"], "guard");
    assert_eq!(denial["rule"], "guard:path-is-outside-workspace-ws1-only");
    assert_eq!(ws.lines("hook-timing/ws1.jsonl")[0]["outcome"], "block");
}

#[test]
fn a_bash_call_the_rules_refuse_is_blocked() {
    let ws = World::new().unwrap();
    let input = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": ws.root.join("ws1/app"), "tool_input": { "command": format!("ls {}", ws.root.join("ws2").display()) } });

    ws.call(&[], &input, &[]).code(2);
}

#[test]
fn the_orchestrator_may_read_but_not_run_arbitrary_commands() {
    let ws = World::new().unwrap();
    let bash = |command: &str| json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": ws.root, "tool_input": { "command": command } });
    let tab = [("OVERBRIDGE_TAB", "@root"), ("OVERBRIDGE_NAME", "")];

    ws.call(&[], &bash("git status"), &tab).success();
    ws.call(&[], &bash("rm -rf x"), &tab).code(2);
}

#[test]
fn an_unreadable_config_blocks_every_call() {
    let ws = World::new().unwrap();

    fs::write(ws.root.join("config.yml"), "version: [unclosed\n").unwrap();

    let stderr = ws
        .call(&[], &read(&ws.root, "Read"), &[])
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
    let ws = World::new().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ob-hook"));

    cmd.env_clear()
        .env("OVERBRIDGE_ROOT", &ws.root)
        .env("OVERBRIDGE_NAME", "ws1")
        .arg("guard")
        .write_stdin(read(&ws.root, "Read").to_string())
        .assert()
        .code(2);
}

#[test]
fn the_orchestrator_removal_of_an_unmarked_workspace_gets_no_allow() {
    let ws = World::new().unwrap();
    let rm = json!({ "hook_event_name": "PreToolUse", "tool_name": "Bash", "cwd": ws.root, "tool_input": { "command": "overbridge rm ws1" } });
    let tab = [("OVERBRIDGE_TAB", "@root"), ("OVERBRIDGE_NAME", "")];
    let out = ws.call(&[], &rm, &tab).get_output().stdout.clone();

    assert!(
        !String::from_utf8_lossy(&out).contains("permissionDecision"),
        "{}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn a_payload_that_is_not_json_is_blocked() {
    let ws = World::new().unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_ob-hook"));

    cmd.env_clear()
        .env("HOME", ws.dir.path())
        .env("OVERBRIDGE_ROOT", &ws.root)
        .arg("guard")
        .write_stdin("nope")
        .assert()
        .code(2);
}

#[rstest]
#[case::refuse_a_lone_poll("refuse", "lone", 2, &["guard"])]
#[case::refuse_passes_a_paired_poll("refuse", "paired", 0, &[])]
#[case::refuse_passes_a_call_it_cannot_place("refuse", "absent", 0, &[])]
#[case::record_only_counts_a_lone_poll("record", "lone", 0, &["would-deny"])]
#[case::record_counts_a_call_it_cannot_place("record", "absent", 0, &["would-deny"])]
#[case::off("off", "lone", 0, &[])]
fn a_lone_poll_follows_the_root_setting(
    #[case] mode: &str,
    #[case] id: &str,
    #[case] code: i32,
    #[case] denials: &[&str],
) {
    let ws = World::new().unwrap();
    let transcript = ws.root.join("ws1/session.jsonl");
    let call = |message: &str, id: &str, name: &str| {
        json!({ "message": { "id": message, "content": [{ "type": "tool_use", "id": id, "name": name }] } })
            .to_string()
    };

    fs::write(
        ws.root.join("config.yml"),
        format!("version: 1\nguard:\n  lone-poll: \"{mode}\"\n"),
    )
    .unwrap();
    fs::write(
        &transcript,
        [
            call("m1", "lone", "Poll"),
            call("m2", "r", "REPL"),
            call("m2", "paired", "Poll"),
        ]
        .join("\n"),
    )
    .unwrap();

    ws.call(
        &["--record"],
        &json!({ "hook_event_name": "PreToolUse", "tool_name": "Poll", "tool_use_id": id, "tool_input": {}, "cwd": ws.root.join("ws1/app"), "transcript_path": transcript }),
        &[],
    )
    .code(code);

    let sources: Vec<String> = ws
        .lines("history/ws1.jsonl")
        .iter()
        .filter(|record| record["kind"] == "denial")
        .filter_map(|record| record["source"].as_str().map(str::to_owned))
        .collect();

    assert_eq!(sources, denials);
}

#[test]
fn a_blocked_plain_question_names_a_damaged_state() {
    let ws = World::new().unwrap();
    let transcript = ws.dir.path().join("transcript.jsonl");

    fs::write(
        &transcript,
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Ship it?"}]}})
            .to_string(),
    )
    .unwrap();
    fs::write(
        ws.root.join(".overbridge/state.json"),
        r#"{"workspaces":{"ws1":{"repos":[]}}}"#,
    )
    .unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_ob-hook"))
        .env_clear()
        .env("HOME", ws.dir.path())
        .env("OVERBRIDGE_ROOT", &ws.root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .write_stdin(json!({"hook_event_name": "Stop", "transcript_path": transcript}).to_string())
        .assert()
        .get_output()
        .clone();
    let said = [out.stdout, out.stderr].concat();

    assert!(
        String::from_utf8_lossy(&said)
            .contains("state.json: workspaces.ws1.repos is an array, not a mapping")
    );
}
