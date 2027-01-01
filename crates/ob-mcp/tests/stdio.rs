use std::error::Error;
use std::os::unix::fs::PermissionsExt as _;

use assert_cmd::Command;
use ob_testkit::temp_dir;
use pretty_assertions::assert_eq;

#[test]
fn hands_its_whole_session_to_ob_mcp() -> Result<(), Box<dyn Error>> {
    let dir = temp_dir()?;
    let cli = dir.path().join("fake-overbridge");
    std::fs::write(&cli, "#!/bin/sh\necho \"$*\"\ncat\n")?;
    std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755))?;

    let out = Command::cargo_bin("ob-mcp")?
        .env("OVERBRIDGE_OB", &cli)
        .write_stdin("request\n")
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();

    assert_eq!(String::from_utf8(out)?, "mcp\nrequest\n");

    Ok(())
}
