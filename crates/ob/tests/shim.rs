//! The `ob` binary against a fake TypeScript CLI that prints what it was given.

use std::error::Error;
use std::os::unix::fs::PermissionsExt;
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

    std::fs::create_dir(dir.path().join(".overbridge"))?;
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
fn mcp_is_served_in_rust_and_the_kill_switch_hands_it_to_typescript() -> Res {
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
        .arg("mcp")
        .write_stdin(ping)
        .assert()
        .code(3)
        .stdout("arg:mcp\nts-ran\n");

    Ok(())
}
