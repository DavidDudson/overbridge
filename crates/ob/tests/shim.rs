//! The `ob` binary against a fake TypeScript CLI that prints what it was given.

use std::error::Error;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use ob_testkit::temp_dir;
use predicates::prelude::*;

type Res = Result<(), Box<dyn Error>>;

/// A script that prints its arguments, one per line, then `marker`, and exits 3.
fn fake_cli(dir: &Path, marker: &str) -> Result<PathBuf, Box<dyn Error>> {
    let path = dir.join("fake-overbridge");
    let script =
        format!("#!/bin/sh\nfor a in \"$@\"; do echo \"arg:$a\"; done\necho {marker}\nexit 3\n");
    std::fs::write(&path, script)?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;

    Ok(path)
}

/// `ob` over the folder holding the fake CLI as its root, so the host's own root and workspace never decide the route.
fn ob(cli: &Path) -> Result<Command, Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob")?;
    cmd.env(ob::TS_CLI_VAR, cli)
        .env("OVERBRIDGE_ROOT", cli.parent().ok_or("no parent")?)
        .env_remove("OVERBRIDGE_NAME");

    Ok(cmd)
}

#[test]
fn runs_the_typescript_cli_with_every_argument_and_its_exit_code() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;

    ob(&cli)?
        .args(["no-such-command", "--all", "two words"])
        .assert()
        .code(3)
        .stdout("arg:no-such-command\narg:--all\narg:two words\nts-ran\n");

    Ok(())
}

#[test]
fn a_ported_command_runs_in_rust() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;

    std::fs::create_dir_all(dir.path().join(".overbridge"))?;
    std::fs::write(
        dir.path().join(".overbridge/state.json"),
        "{\"version\":1,\"workspaces\":{}}\n",
    )?;
    ob(&cli)?
        .arg("status")
        .assert()
        .success()
        .stdout(predicate::str::contains("ts-ran").not());

    Ok(())
}

#[test]
fn a_missing_typescript_cli_is_named_in_the_error() -> Res {
    Command::cargo_bin("ob")?
        .env(ob::TS_CLI_VAR, "/nonexistent/overbridge")
        .arg("no-such-command")
        .assert()
        .failure()
        .stderr(predicate::str::contains("/nonexistent/overbridge"));

    Ok(())
}

#[test]
fn mcp_is_served_in_rust() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let ping = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";

    ob(&cli)?
        .env("OVERBRIDGE_ROOT", dir.path())
        .env_remove("OVERBRIDGE_NAME")
        .env_remove("OVERBRIDGE_TAB")
        .arg("mcp")
        .write_stdin(ping)
        .assert()
        .success()
        .stdout("{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n");

    Ok(())
}

/// A root whose `.overbridge` is the history golden meta folder.
fn history_root() -> Result<tempfile::TempDir, Box<dyn Error>> {
    let dir = temp_dir()?;
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden");

    std::os::unix::fs::symlink(golden.join("meta"), dir.path().join(".overbridge"))?;
    std::fs::write(dir.path().join("config.yml"), "version: 1\n")?;

    Ok(dir)
}

fn history(cli: &Path, root: &Path, args: &[&str]) -> Result<Command, Box<dyn Error>> {
    let mut cmd = ob(cli)?;
    cmd.env("OVERBRIDGE_ROOT", root)
        .env_remove("OVERBRIDGE_NAME")
        .arg("history")
        .args(args);

    Ok(cmd)
}

#[test]
fn history_is_answered_in_rust() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let root = history_root()?;
    let want = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden/hooks.txt"),
    )?;

    history(&cli, root.path(), &["--by", "hooks"])?
        .assert()
        .success()
        .stdout(want);

    Ok(())
}

#[test]
fn a_history_error_is_the_errors_line_and_exit_1() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let on = history_root()?;

    history(&cli, on.path(), &["--ws", "nosuch"])?
        .assert()
        .code(1)
        .stdout("")
        .stderr("overbridge: no history for nosuch\n");

    Ok(())
}

#[test]
fn stats_export_is_answered_in_rust() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let root = history_root()?;
    let out = ob(&cli)?
        .env("OVERBRIDGE_ROOT", root.path())
        .env_remove("OVERBRIDGE_NAME")
        .args(["stats", "export", "--offline", "--out", "-"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out)?;

    assert!(
        text.starts_with("{\"overbridge_export_version\":1,\"type\":\"manifest\""),
        "{text}"
    );
    assert!(!text.contains("ts-ran"), "ran the TypeScript CLI");

    Ok(())
}

#[test]
fn a_stats_export_error_is_the_errors_line_and_exit_1() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let on = history_root()?;

    ob(&cli)?
        .env("OVERBRIDGE_ROOT", on.path())
        .env_remove("OVERBRIDGE_NAME")
        .args(["stats", "export", "--ws", "nosuch", "--out", "-"])
        .assert()
        .code(1)
        .stdout("")
        .stderr("overbridge: no history for nosuch\n");

    Ok(())
}
