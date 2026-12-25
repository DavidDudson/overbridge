//! Two `ob-hook agent-gate` processes share one gate folder: each counts the other's reservations.

use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pretty_assertions::assert_eq;

/// Run the gate in `root` with a wait of one second; gives its exit code and stderr.
fn gate(root: &Path, stdin: &str) -> Result<(Option<i32>, String), Box<dyn Error>> {
    ob_hook(root, &["agent-gate", "--wait-seconds", "1"], stdin)
}

fn ob_hook(
    root: &Path,
    args: &[&str],
    stdin: &str,
) -> Result<(Option<i32>, String), Box<dyn Error>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_ob-hook"))
        .args(args)
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| io::Error::other(format!("ob-hook did not start: {err}")))?;

    child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("the gate's stdin is piped"))?
        .write_all(stdin.as_bytes())?;

    let out = child.wait_with_output()?;

    Ok((out.status.code(), String::from_utf8(out.stderr)?))
}

fn fresh() -> io::Result<(tempfile::TempDir, PathBuf)> {
    let dir = tempfile::tempdir()?;
    let root = fs::canonicalize(dir.path())?;

    fs::write(root.join("config.yml"), "agent-gate:\n  max-running: 1\n")?;

    Ok((dir, root))
}

fn reservations(root: &Path) -> io::Result<usize> {
    Ok(fs::read_dir(root.join(".overbridge/agent-gate"))?
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .count())
}

#[test]
fn a_start_the_gate_allowed_holds_the_next_at_the_cap() -> Result<(), Box<dyn Error>> {
    let input = r#"{"hook_event_name":"PreToolUse","tool_name":"Agent","tool_input":{}}"#;

    let (_dir, root) = fresh()?;

    assert_eq!(gate(&root, input)?, (Some(0), String::new()));
    assert_eq!(reservations(&root)?, 1);

    let (code, stderr) = gate(&root, input)?;

    assert_eq!(code, Some(2));
    assert!(
        stderr.contains("1 subagents already run across the workspaces (max 1)"),
        "stderr was {stderr:?}"
    );
    assert_eq!(reservations(&root)?, 1, "a refused start reserves nothing");

    Ok(())
}

#[test]
fn a_started_subagent_counts_once_toward_the_cap() -> Result<(), Box<dyn Error>> {
    let call = r#"{"hook_event_name":"PreToolUse","tool_name":"Agent","tool_input":{"subagent_type":"Explore"}}"#;
    let started = r#"{"hook_event_name":"SubagentStart","agent_id":"a1","agent_type":"Explore"}"#;

    let (_dir, root) = fresh()?;

    fs::write(
        root.join("config.yml"),
        "agent-gate:\n  max-running: 2\n  max-cpu-percent: 1000\n",
    )?;

    assert_eq!(gate(&root, call)?, (Some(0), String::new()));
    assert_eq!(ob_hook(&root, &[], started)?.0, Some(0));
    assert_eq!(reservations(&root)?, 0);
    assert_eq!(gate(&root, call)?, (Some(0), String::new()));
    assert_eq!(gate(&root, call)?.0, Some(2));

    Ok(())
}

#[test]
fn a_subagents_own_call_is_not_gated() -> Result<(), Box<dyn Error>> {
    let own = r#"{"hook_event_name":"PreToolUse","tool_name":"Agent","agent_id":"a1"}"#;

    let (_dir, root) = fresh()?;

    assert_eq!(gate(&root, own)?, (Some(0), String::new()));
    assert!(!root.join(".overbridge/agent-gate").exists() || reservations(&root)? == 0);

    Ok(())
}
