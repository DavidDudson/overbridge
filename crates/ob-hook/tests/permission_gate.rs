//! `ob-hook permission-gate` against `proto/fixtures/permission/cases.json` and end to end over a real store.

use std::error::Error;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use ob_fs::{Pace as _, SystemPace};
use ob_hook::permission_gate::{Answer, prompt_argv, prompt_output, too_long};
use pretty_assertions::assert_eq;
use serde_json::Value;

type Outcome = Result<(), Box<dyn Error>>;

const CASES: &str = include_str!("../../../proto/fixtures/permission/cases.json");

#[test]
fn the_argv_and_the_length_check_match_the_typescript_gate() -> Outcome {
    let cases: Value = serde_json::from_str(CASES)?;

    for case in cases["argvs"].as_array().ok_or("argvs")? {
        let want: Vec<String> = serde_json::from_value(case["argv"].clone())?;

        assert_eq!(
            prompt_argv(&case["input"]),
            want,
            "argv of {}",
            case["input"]
        );
        assert_eq!(
            too_long(&case["input"]),
            case["tooLong"].as_bool().ok_or("tooLong")?,
            "too long: {}",
            case["input"]
        );
    }

    Ok(())
}

#[test]
fn the_answers_match_the_typescript_gate() -> Outcome {
    let cases: Value = serde_json::from_str(CASES)?;
    let outputs = &cases["outputs"];

    for (word, answer) in [
        ("allowed", Answer::Allowed),
        ("declined", Answer::Declined),
        ("timeout", Answer::Timeout),
        ("gone", Answer::Gone),
        ("too-long", Answer::TooLong),
    ] {
        assert_eq!(
            prompt_output(answer, None),
            outputs[word].as_str().ok_or(word)?,
            "answer {word}"
        );
    }

    Ok(())
}

const PROMPT_ON: &str = "request:\n  prompts: true\n  prompt-timeout-seconds: 1\n";

fn root_with(config: &str) -> Result<(tempfile::TempDir, std::path::PathBuf), Box<dyn Error>> {
    let dir = tempfile::tempdir()?;
    let root = fs::canonicalize(dir.path())?;

    fs::write(root.join("config.yml"), config)?;

    Ok((dir, root))
}

/// Run the hook over `input`; `answer` runs while it waits.
fn gate(
    root: &Path,
    input: &str,
    answer: impl FnOnce(&Path) + Send,
) -> Result<(Option<i32>, String), Box<dyn Error>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ob-hook"))
        .arg("permission-gate")
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    child
        .stdin
        .take()
        .ok_or("stdin is piped")?
        .write_all(input.as_bytes())?;

    std::thread::scope(|scope| {
        scope.spawn(|| answer(root));
    });

    let out = child.wait_with_output()?;

    Ok((out.status.code(), String::from_utf8(out.stdout)?))
}

fn stored(root: &Path) -> Option<std::path::PathBuf> {
    fs::read_dir(root.join(".overbridge/requests"))
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.extension().is_some_and(|ext| ext == "json")
                && path.file_name().is_some_and(|name| name != "grants.json")
        })
}

/// Wait for the hook's request, then set the user's decision as `overbridge request approve` does.
fn decide(root: &Path, status: &str) {
    for _ in 0..200 {
        if let Some(path) = stored(root)
            && let Ok(text) = fs::read_to_string(&path)
        {
            // Renamed into place: the gate takes a half-written request for a vanished one.
            let next = path.with_extension("tmp");
            let decided = text.replace(
                "\"status\": \"pending\"",
                &format!("\"status\": \"{status}\""),
            );
            drop(fs::write(&next, decided).and_then(|()| fs::rename(&next, &path)));

            return;
        }

        SystemPace.pause(std::time::Duration::from_millis(10));
    }
}

const BASH: &str = r#"{"hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"git push"}}"#;

#[test]
fn an_approved_prompt_is_allowed_once() -> Outcome {
    let (_dir, root) = root_with(PROMPT_ON)?;
    let (code, stdout) = gate(&root, BASH, |root| decide(root, "done"))?;

    assert_eq!(
        (code, stdout),
        (
            Some(0),
            format!("{}\n", prompt_output(Answer::Allowed, None))
        )
    );

    Ok(())
}

#[test]
fn a_denied_prompt_tells_the_agent_to_carry_on() -> Outcome {
    let (_dir, root) = root_with(PROMPT_ON)?;
    let (code, stdout) = gate(&root, BASH, |root| decide(root, "denied"))?;

    assert_eq!(
        (code, stdout),
        (
            Some(0),
            format!("{}\n", prompt_output(Answer::Declined, None))
        )
    );

    Ok(())
}

#[test]
fn a_denial_note_reaches_the_agent() -> Outcome {
    let (_dir, root) = root_with(PROMPT_ON)?;
    let (_, stdout) = gate(&root, BASH, |root| {
        decide(root, r#"denied", "note": "open a PR instead"#);
    })?;
    let output: Value = serde_json::from_str(&stdout)?;
    let message = output["hookSpecificOutput"]["decision"]["message"]
        .as_str()
        .ok_or("message")?;

    assert!(
        message.ends_with(" The user's note: open a PR instead"),
        "{message}"
    );

    Ok(())
}

#[test]
fn an_unanswered_prompt_times_out_and_is_audited() -> Outcome {
    let (_dir, root) = root_with(PROMPT_ON)?;
    let (code, stdout) = gate(&root, BASH, |_| {})?;
    let audit = fs::read_to_string(root.join(".overbridge/requests/audit.jsonl"))?;

    assert_eq!(
        (code, stdout),
        (
            Some(0),
            format!("{}\n", prompt_output(Answer::Timeout, None))
        )
    );
    assert_eq!(
        audit
            .lines()
            .map(|line| serde_json::from_str::<Value>(line).map(|value| value["event"].clone()))
            .collect::<Result<Vec<_>, _>>()?,
        ["created", "prompt-timeout"]
    );

    Ok(())
}

#[test]
fn what_the_gate_leaves_to_claude_prints_nothing() -> Outcome {
    let question = r#"{"tool_name":"AskUserQuestion","tool_input":{}}"#;
    let (_off, root_off) = root_with("")?;
    let (_on, root_on) = root_with(PROMPT_ON)?;

    for (root, input) in [
        (&root_off, BASH),
        (&root_on, question),
        (&root_on, "not json"),
    ] {
        assert_eq!(
            gate(root, input, |_| {})?,
            (Some(0), String::new()),
            "input {input}"
        );
        assert!(stored(root).is_none(), "nothing is stored for {input}");
    }

    Ok(())
}

#[test]
fn a_call_too_long_to_show_is_declined_unstored() -> Outcome {
    let (_dir, root) = root_with(PROMPT_ON)?;
    let input = format!(
        r#"{{"tool_name":"Bash","tool_input":{{"command":"{}"}}}}"#,
        "x".repeat(4097)
    );
    let (code, stdout) = gate(&root, &input, |_| {})?;

    assert_eq!(
        (code, stdout),
        (
            Some(0),
            format!("{}\n", prompt_output(Answer::TooLong, None))
        )
    );
    assert!(stored(&root).is_none());

    Ok(())
}
