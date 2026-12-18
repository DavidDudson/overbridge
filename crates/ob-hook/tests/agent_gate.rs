//! The TypeScript gate (`bun src/cli.ts agent-gate`) and this binary share one gate folder: a start either one allowed is a reservation the other counts.
//! `OB_HOOK_INTEROP=skip` skips it where `bun` is not installed.

use std::error::Error;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use pretty_assertions::assert_eq;

#[derive(Clone, Copy)]
enum Side {
    Rust,
    TypeScript,
}

fn repo() -> io::Result<PathBuf> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .map(Path::to_path_buf)
        .ok_or_else(|| io::Error::other("the crate sits two folders below the repo root"))
}

/// Run the gate on `side` in `root` with a wait of one second; gives its exit code and stderr.
fn gate(side: Side, root: &Path, stdin: &str) -> Result<(Option<i32>, String), Box<dyn Error>> {
    let mut command = match side {
        Side::Rust => {
            let mut command = Command::new(env!("CARGO_BIN_EXE_ob-hook"));

            command.arg("agent-gate");
            command
        }
        Side::TypeScript => {
            let mut command = Command::new("bun");

            command
                .args(["src/cli.ts", "agent-gate"])
                .current_dir(repo()?);
            command
        }
    };
    let mut child = command
        .args(["--wait-seconds", "1"])
        .env("OVERBRIDGE_ROOT", root)
        .env("OVERBRIDGE_NAME", "ws1")
        .env("OVERBRIDGE_NO_HOOK_TIMING", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            io::Error::other(format!(
                "bun is required for this test (set OB_HOOK_INTEROP=skip to skip): {err}"
            ))
        })?;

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
fn a_start_one_gate_allowed_holds_the_other_at_the_cap() -> Result<(), Box<dyn Error>> {
    if std::env::var("OB_HOOK_INTEROP").is_ok_and(|value| value == "skip") {
        return Ok(());
    }

    let input = r#"{"hook_event_name":"PreToolUse","tool_name":"Agent","tool_input":{}}"#;

    for (first, second) in [
        (Side::Rust, Side::TypeScript),
        (Side::TypeScript, Side::Rust),
    ] {
        let (_dir, root) = fresh()?;

        assert_eq!(gate(first, &root, input)?, (Some(0), String::new()));
        assert_eq!(reservations(&root)?, 1);

        let (code, stderr) = gate(second, &root, input)?;

        assert_eq!(code, Some(2));
        assert!(
            stderr.contains("1 subagents already run across the workspaces (max 1)"),
            "stderr was {stderr:?}"
        );
        assert_eq!(reservations(&root)?, 1, "a refused start reserves nothing");
    }

    Ok(())
}

#[test]
fn a_subagents_own_call_is_not_gated_by_either() -> Result<(), Box<dyn Error>> {
    if std::env::var("OB_HOOK_INTEROP").is_ok_and(|value| value == "skip") {
        return Ok(());
    }

    let own = r#"{"hook_event_name":"PreToolUse","tool_name":"Agent","agent_id":"a1"}"#;

    for side in [Side::Rust, Side::TypeScript] {
        let (_dir, root) = fresh()?;

        assert_eq!(gate(side, &root, own)?, (Some(0), String::new()));
        assert!(!root.join(".overbridge/agent-gate").exists() || reservations(&root)? == 0);
    }

    Ok(())
}
