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
        .env_remove("OVERBRIDGE_NAME")
        .env_remove(ob::KILL_SWITCH);

    Ok(cmd)
}

#[test]
fn runs_the_typescript_cli_with_every_argument_and_its_exit_code() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;

    ob(&cli)?
        .args(["status", "--all", "two words"])
        .assert()
        .code(3)
        .stdout("arg:status\narg:--all\narg:two words\nts-ran\n");

    Ok(())
}

#[test]
fn kill_switch_still_runs_typescript() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;

    ob(&cli)?
        .env(ob::KILL_SWITCH, "1")
        .arg("status")
        .assert()
        .code(3)
        .stdout(predicate::str::ends_with("ts-ran\n"));

    Ok(())
}

#[test]
fn a_ported_command_runs_in_rust_by_default_and_not_with_cli_off() -> Res {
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

    std::fs::write(dir.path().join("config.yml"), "rust:\n  cli: off\n")?;
    ob(&cli)?
        .arg("status")
        .assert()
        .code(3)
        .stdout(predicate::str::ends_with("ts-ran\n"));

    Ok(())
}

#[test]
fn a_missing_typescript_cli_is_named_in_the_error() -> Res {
    Command::cargo_bin("ob")?
        .env(ob::TS_CLI_VAR, "/nonexistent/overbridge")
        .arg("phase")
        .assert()
        .failure()
        .stderr(predicate::str::contains("/nonexistent/overbridge"));

    Ok(())
}

#[test]
fn mcp_is_served_in_rust_and_the_kill_switch_does_not_reach_it() -> Res {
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

    ob(&cli)?
        .env(ob::KILL_SWITCH, "1")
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

/// A root whose `.overbridge` is the history golden meta folder, with `rust.cli` set to `cli`.
fn history_root(cli: &str) -> Result<tempfile::TempDir, Box<dyn Error>> {
    let dir = temp_dir()?;
    let golden = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden");

    std::os::unix::fs::symlink(golden.join("meta"), dir.path().join(".overbridge"))?;
    std::fs::write(
        dir.path().join("config.yml"),
        format!("version: 1\nrust:\n  cli: {cli}\n"),
    )?;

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
fn history_is_answered_in_rust_when_cli_is_on() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let root = history_root("on")?;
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
fn history_is_answered_in_rust_whatever_the_mode_or_kill_switch_says() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let off = history_root("off")?;
    let on = history_root("on")?;
    let want = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ob-history/tests/golden/hooks.txt"),
    )?;

    history(&cli, off.path(), &["--by", "hooks"])?
        .assert()
        .success()
        .stdout(want.clone());
    history(&cli, on.path(), &["--by", "hooks"])?
        .env(ob::KILL_SWITCH, "1")
        .assert()
        .success()
        .stdout(want);

    Ok(())
}

#[test]
fn a_history_error_is_the_errors_line_and_exit_1() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let on = history_root("on")?;

    history(&cli, on.path(), &["--ws", "nosuch"])?
        .assert()
        .code(1)
        .stdout("")
        .stderr("overbridge: no history for nosuch\n");

    Ok(())
}

#[test]
fn stats_export_is_answered_in_rust_whatever_the_mode_or_kill_switch_says() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;

    for (mode, kill) in [("on", false), ("off", false), ("on", true)] {
        let root = history_root(mode)?;
        let mut cmd = ob(&cli)?;
        cmd.env("OVERBRIDGE_ROOT", root.path())
            .env_remove("OVERBRIDGE_NAME")
            .args(["stats", "export", "--offline", "--out", "-"]);
        if kill {
            cmd.env(ob::KILL_SWITCH, "1");
        }
        let out = cmd.assert().success().get_output().stdout.clone();
        let text = String::from_utf8(out)?;

        assert!(
            text.starts_with("{\"overbridge_export_version\":1,\"type\":\"manifest\""),
            "{mode} {kill}: {text}"
        );
        assert!(
            !text.contains("ts-ran"),
            "{mode} {kill}: ran the TypeScript CLI"
        );
    }

    Ok(())
}

#[test]
fn a_stats_export_error_is_the_errors_line_and_exit_1() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path(), "ts-ran")?;
    let on = history_root("on")?;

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
