//! What the binary does with a payload it does not record: hand the same bytes to the TypeScript hook (`OVERBRIDGE_TS`) and
//! leave its output and exit code alone. A recorded payload never starts it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "integration tests: a failed unwrap is the failure"
)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// A stand-in TypeScript CLI that writes its arguments and its stdin under `$OUT`.
fn fake_ts(dir: &Path) -> std::path::PathBuf {
    let script = dir.join("ts.sh");

    fs::write(
        &script,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$OUT/args\"\ncat > \"$OUT/stdin\"\n",
    )
    .unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();

    script
}

/// Run the binary on `stdin`; returns what the fake TypeScript CLI saw, if it ran, and whether the agent state file exists.
fn run(stdin: &str, extra_env: &[(&str, &str)]) -> (Option<(String, String)>, bool) {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out");
    let root = dir.path().join("root");

    fs::create_dir_all(&out).unwrap();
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
        .env("OVERBRIDGE_TS", fake_ts(dir.path()))
        .env("OUT", &out)
        .write_stdin(stdin);

    for (k, v) in extra_env {
        cmd.env(k, v);
    }

    cmd.assert().success().stdout("");

    let seen = fs::read_to_string(out.join("args")).ok().map(|args| {
        (
            args,
            fs::read_to_string(out.join("stdin")).unwrap_or_default(),
        )
    });

    (seen, root.join(".overbridge/agent/ws1.json").exists())
}

#[rstest]
#[case::stop(r#"{"hook_event_name":"Stop"}"#, &[], false)]
#[case::unknown_event(r#"{"hook_event_name":"SomethingNew"}"#, &[], true)]
#[case::prompt(r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#, &[], false)]
#[case::kill_switch(r#"{"hook_event_name":"PreToolUse","tool_name":"Read"}"#, &[("OVERBRIDGE_NO_RUST", "1")], true)]
#[case::not_json("not json at all", &[], true)]
#[case::missing_file(r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Read","error":"File does not exist."}"#, &[], false)]
#[case::missing_file_hint_off(r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Read","error":"File does not exist."}"#, &[("OVERBRIDGE_NO_MISSING_HINT", "1")], false)]
#[case::missing_path_in_bash(r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Bash","error":"No such file or directory"}"#, &[], false)]
#[case::recorded(r#"{"hook_event_name":"PreToolUse","tool_name":"Read"}"#, &[], false)]
fn typescript_runs_only_for_what_rust_does_not_record(
    #[case] stdin: &str,
    #[case] env: &[(&str, &str)],
    #[case] ts_runs: bool,
) {
    let (seen, recorded) = run(stdin, env);

    assert_eq!(seen.is_some(), ts_runs, "TypeScript ran");

    if let Some((args, got)) = seen {
        assert_eq!(
            (args.as_str(), got.as_str()),
            ("hook\n", stdin),
            "it is called as `hook` with the payload untouched"
        );
        assert!(!recorded, "Rust recorded nothing");
    } else {
        assert!(recorded, "Rust recorded the call");
    }
}
