//! `gh pr merge` of a named PR outside any workspace, with a `gh` script on `PATH` as the process boundary.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::process::Command;

use pretty_assertions::assert_eq;

#[test]
fn a_named_pr_is_held_outside_a_workspace_by_its_registered_name() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let findings = root.path().join(".overbridge/findings");
    let bin = root.path().join("bin");

    fs::create_dir_all(&findings)?;
    fs::create_dir_all(&bin)?;
    fs::write(
        root.path().join("repos.toml"),
        "[repos.api]\nurl = \"git@github.com:acme/api-service.git\"\n",
    )?;
    fs::write(
        findings.join("gone.jsonl"),
        "{\"kind\":\"finding\",\"id\":\"a1\",\"at\":1,\"ws\":\"gone\",\"repo\":\"api\",\"branch\":\"feat\",\"file\":\"a.rs\",\"line\":3}\n",
    )?;
    fs::write(
        bin.join("gh"),
        "#!/bin/sh\ncase \"$2\" in view) echo '{\"headRefName\":\"feat\",\"number\":12}';; esac\n",
    )?;
    fs::set_permissions(bin.join("gh"), fs::Permissions::from_mode(0o755))?;

    let path = std::env::var("PATH").unwrap_or_default();
    let merged = |next: &str| {
        Command::new(env!("CARGO_BIN_EXE_ob"))
            .args(["gh", "pr", "merge", "12", "-R", "acme/api-service"])
            .current_dir(root.path())
            .env_clear()
            .env("HOME", root.path())
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("OVERBRIDGE_ROOT", root.path())
            .env("OVERBRIDGE_NO_SERVER", "1")
            .env("OVERBRIDGE_NEXT", next)
            .output()
    };
    let held = merged("1")?;

    assert_eq!(
        (
            held.status.success(),
            String::from_utf8_lossy(&held.stderr).contains("feat has 1 undecided")
        ),
        (false, true)
    );
    assert_eq!(merged("0")?.status.success(), true);
    Ok(())
}

#[test]
fn a_stack_submit_reaches_its_gate_through_the_binary() -> std::io::Result<()> {
    let root = tempfile::tempdir()?;
    let out = Command::new(env!("CARGO_BIN_EXE_ob"))
        .args(["gh", "stack", "submit", "--auto"])
        .current_dir(root.path())
        .env_clear()
        .env("HOME", root.path())
        .env("OVERBRIDGE_ROOT", root.path())
        .env("OVERBRIDGE_NO_SERVER", "1")
        .env("OVERBRIDGE_NEXT", "1")
        .output()?;
    let said = String::from_utf8_lossy(&out.stderr);

    assert_eq!(out.status.success(), false, "{said}");
    assert!(!said.contains("gh issues"), "{said}");
    assert!(said.contains("workspace"), "{said}");
    Ok(())
}
