//! `ob config set` and `show` through the real binary: the file it writes, the notes on stderr and the refusal inside an agent session.

use std::error::Error;

use assert_cmd::Command;
use ob_testkit::temp_dir;
use predicates::prelude::*;
use rstest::rstest;

type Res = Result<(), Box<dyn Error>>;

fn ob(root: &std::path::Path) -> Result<Command, Box<dyn Error>> {
    let mut cmd = Command::cargo_bin("ob")?;
    cmd.env("OVERBRIDGE_ROOT", root)
        .env_remove("OVERBRIDGE_NAME")
        .env_remove("OVERBRIDGE_TAB")
        .env_remove("CLAUDECODE");

    Ok(cmd)
}

#[test]
fn set_writes_one_value_and_show_reads_it_back() -> Res {
    let dir = temp_dir()?;
    let file = dir.path().join("config.yml");

    std::fs::write(&file, "# mine\ndefaults:\n  ide: vscode # editor\n")?;
    ob(dir.path())?
        .args(["config", "set", "defaults.ide", "zed"])
        .assert()
        .success()
        .stderr(predicate::str::contains("defaults.ide = \"zed\""));

    assert_eq!(
        std::fs::read_to_string(&file)?,
        "# mine\ndefaults:\n  ide: zed # editor\n"
    );

    ob(dir.path())?
        .args(["config", "get", "ide.name"])
        .arg(dir.path())
        .assert()
        .success()
        .stdout("zed\n");

    Ok(())
}

#[test]
fn set_refuses_an_unknown_key_and_leaves_the_file() -> Res {
    let dir = temp_dir()?;
    let file = dir.path().join("config.yml");

    std::fs::write(&file, "defaults:\n  ide: vscode\n")?;
    ob(dir.path())?
        .args(["config", "set", "defaults.idee", "x"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains(
            "unknown key 'idee' under defaults",
        ));

    assert_eq!(
        std::fs::read_to_string(&file)?,
        "defaults:\n  ide: vscode\n"
    );

    Ok(())
}

#[rstest]
#[case::in_a_workspace("w1")]
#[case::outside_one("")]
fn an_agent_cannot_switch_a_mod_off(#[case] workspace: &str) -> Res {
    let dir = temp_dir()?;

    ob(dir.path())?
        .env("CLAUDECODE", "1")
        .env("OVERBRIDGE_NAME", workspace)
        .env_remove("OVERBRIDGE_TAB")
        .args(["config", "set", "mods-off", "[compact-work]"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("for the user"));

    assert!(!dir.path().join("config.yml").exists());

    Ok(())
}

#[test]
fn set_is_refused_in_an_agent_session_inside_a_workspace() -> Res {
    let dir = temp_dir()?;
    let file = dir.path().join("config.yml");

    std::fs::write(&file, "defaults:\n  ide: vscode\n")?;
    ob(dir.path())?
        .env("CLAUDECODE", "1")
        .env("OVERBRIDGE_NAME", "w1")
        .args(["config", "set", "defaults.ide", "zed"])
        .assert()
        .code(1)
        .stderr(predicate::str::contains("for the user"));

    assert_eq!(
        std::fs::read_to_string(&file)?,
        "defaults:\n  ide: vscode\n"
    );

    Ok(())
}
