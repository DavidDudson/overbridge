//! An unrecorded payload (unknown event, non-JSON text) is dropped quietly.

use std::error::Error;
use std::fs;

use assert_cmd::Command;
use pretty_assertions::assert_eq;
use rstest::rstest;

/// Run the binary with `args` on `stdin`; returns its stdout and whether the agent state file exists.
fn run(
    args: &[&str],
    stdin: &str,
    extra_env: &[(&str, &str)],
) -> Result<(String, bool), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("root");

    fs::create_dir_all(root.join(".overbridge/top-refresh"))?;
    fs::write(root.join(".overbridge/top-refresh/ws1"), "")?;

    let mut cmd = Command::cargo_bin("ob-hook")?;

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

    Ok((
        String::from_utf8(out)?,
        root.join(".overbridge/agent/ws1.json").exists(),
    ))
}

#[rstest]
#[case::stop(r#"{"hook_event_name":"Stop"}"#, &[], true)]
#[case::unknown_event(r#"{"hook_event_name":"SomethingNew"}"#, &[], false)]
#[case::prompt(r#"{"hook_event_name":"UserPromptSubmit","prompt":"hi"}"#, &[], true)]
#[case::not_json("not json at all", &[], false)]
#[case::missing_file(r#"{"hook_event_name":"PostToolUseFailure","tool_name":"Read","error":"File does not exist."}"#, &[], true)]
#[case::recorded(r#"{"hook_event_name":"PostToolUse","tool_name":"Read"}"#, &[], true)]
fn only_a_known_event_is_recorded(
    #[case] stdin: &str,
    #[case] env: &[(&str, &str)],
    #[case] recorded: bool,
) -> Result<(), Box<dyn Error>> {
    let (stdout, state) = run(&[], stdin, env)?;

    assert_eq!(state, recorded, "the agent state was written");

    if !recorded {
        assert_eq!(stdout, "", "nothing is printed for a dropped event");
    }

    Ok(())
}

#[test]
fn a_tool_call_that_reaches_a_bare_hook_is_blocked() -> Result<(), Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob-hook")?;

    cmd.env_clear()
        .write_stdin(r#"{"hook_event_name":"PreToolUse","tool_name":"Bash"}"#)
        .assert()
        .code(2);

    Ok(())
}
