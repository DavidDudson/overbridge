//! The `ob-mcp` binary over real pipes with a fake CLI: replies, the session marker, and the child's environment.

use std::error::Error;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use assert_cmd::Command;
use ob_testkit::temp_dir;
use pretty_assertions::assert_eq;

type Res = Result<(), Box<dyn Error>>;

/// A script that prints its arguments joined by spaces and the workspace it runs for.
fn fake_cli(dir: &Path) -> Result<PathBuf, Box<dyn Error>> {
    let path = dir.join("fake-overbridge");
    std::fs::write(&path, "#!/bin/sh\necho \"$* in $OVERBRIDGE_NAME\"\n")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;

    Ok(path)
}

#[test]
fn serves_requests_over_stdio_and_clears_its_marker_on_exit() -> Res {
    let dir = temp_dir()?;
    let cli = fake_cli(dir.path())?;
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"item_view","arguments":{"id":7}}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
    );

    let out = Command::cargo_bin("ob-mcp")?
        .env("OVERBRIDGE_TS", &cli)
        .env("OVERBRIDGE_ROOT", dir.path())
        .env("OVERBRIDGE_NAME", "ws1")
        .env_remove("OVERBRIDGE_TAB")
        .write_stdin(input)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    assert_eq!(
        String::from_utf8(out)?,
        "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[{\"type\":\"text\",\"text\":\"item view 7 in ws1\"}],\"isError\":false}}\n"
    );
    assert!(
        !dir.path().join(".overbridge/agent/ws1.mcp").exists(),
        "the marker goes when stdin closes"
    );

    Ok(())
}

#[test]
fn an_orchestrator_tab_lists_the_orchestrator_tools() -> Res {
    let dir = temp_dir()?;
    let out = Command::cargo_bin("ob-mcp")?
        .env("OVERBRIDGE_TS", fake_cli(dir.path())?)
        .env("OVERBRIDGE_ROOT", dir.path())
        .env("OVERBRIDGE_TAB", "@root")
        .env_remove("OVERBRIDGE_NAME")
        .write_stdin("{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(out)?;

    assert!(
        text.contains(r#""name":"send""#),
        "orchestrator tool listed"
    );
    assert!(!text.contains(r#""name":"phase""#), "workspace tool hidden");

    Ok(())
}
