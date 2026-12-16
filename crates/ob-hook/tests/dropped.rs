//! What the binary does with a payload it does not record (an event it does not know, text that is not JSON, the kill switch): it drops it
//! quietly. agy reads a JSON answer from every hook, so it always gets `{}`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// Run the binary with `args` on `stdin`; returns its stdout and whether the agent state file exists.
fn run(args: &[&str], stdin: &str, extra_env: &[(&str, &str)]) -> (String, bool) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");

    // a fresh top cache, so the hook starts no refresh of its own
    fs::create_dir_all(root.join(".overbridge/top")).unwrap();
    fs::write(root.join(".overbridge/top/ws1.json"), "{}").unwrap();

    let mut cmd = Command::cargo_bin("ob-hook").unwrap();

    cmd.env_clear()
        .env("PATH", std::env::var("PATH").unwrap_or_default())
        .env("HOME", dir.path())
        .env("OVERBRIDGE_ROOT", &root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .args(args)
        .write_stdin(stdin);

    for (key, value) in extra_env {
        cmd.env(key, value);
    }

    let out = cmd.assert().success().get_output().stdout.clone();

    (
        String::from_utf8(out).unwrap(),
        root.join(".overbridge/agent/ws1.json").exists(),
    )
}

#[rstest]
#[case::stop(r#"{"hook_event_name":"Stop"}"#, &[], true)]
#[case::unknown_event(r#"{"hook_event_name":"SomethingNew"}"#, &[], false)]
#[case::prompt(r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#, &[], true)]
#[case::kill_switch(r#"{"hook_event_name":"PreToolUse","tool_name":"Read"}"#, &[("OVERBRIDGE_NO_RUST", "1")], false)]
#[case::not_json("not json at all", &[], false)]
#[case::missing_file(r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Read","error":"File does not exist."}"#, &[], true)]
#[case::recorded(r#"{"hook_event_name":"PreToolUse","tool_name":"Read"}"#, &[], true)]
fn only_a_known_event_is_recorded(
    #[case] stdin: &str,
    #[case] env: &[(&str, &str)],
    #[case] recorded: bool,
) {
    let (stdout, state) = run(&[], stdin, env);

    assert_eq!(state, recorded, "the agent state was written");

    if !recorded {
        assert_eq!(stdout, "", "nothing is printed for a dropped event");
    }
}

#[rstest]
#[case::session(r#"{"hookEventName":"SessionStart","conversationId":"c1"}"#, true)]
#[case::tool(r#"{"hookEventName":"PostToolUse","toolCall":{"name":"read_file","args":{"AbsolutePath":"/x"}}}"#, true)]
#[case::unknown_event(r#"{"hookEventName":"SomethingNew"}"#, false)]
#[case::not_json("not json", false)]
fn agy_always_gets_an_answer(#[case] stdin: &str, #[case] recorded: bool) {
    let (stdout, state) = run(&["--agy"], stdin, &[]);

    assert_eq!(stdout, "{}\n");
    assert_eq!(state, recorded, "the agent state was written");
}
