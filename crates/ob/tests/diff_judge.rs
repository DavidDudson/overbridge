//! `ob diff judge` records every verdict it is given, or none, and needs a workspace.

use std::error::Error;

use assert_cmd::Command;
use ob_testkit::temp_dir;
use rstest::rstest;

type Res = Result<(), Box<dyn Error>>;

#[rstest]
#[case::recorded(
    r#"[{"key":"a1","matters":true,"rule":"errors","why":"drops the error"},{"key":"b2","matters":false,"why":"renames a local"}]"#,
    0,
    Some(r#"{
  "a1": {
    "matters": true,
    "rule": "errors",
    "by": "agent",
    "why": "drops the error"
  },
  "b2": {
    "matters": false,
    "rule": "routine",
    "by": "agent",
    "why": "renames a local"
  }
}
"#)
)]
#[case::unknown_rule(
    r#"[{"key":"a1","matters":false,"why":"fine"},{"key":"b2","matters":true,"rule":"style","why":"x"}]"#,
    1,
    None
)]
#[case::no_why(r#"[{"key":"a1","matters":false,"why":" "}]"#, 1, None)]
fn verdicts_are_recorded_together_or_not_at_all(
    #[case] verdicts: &str,
    #[case] code: i32,
    #[case] stored: Option<&str>,
) -> Res {
    let dir = temp_dir()?;

    Command::cargo_bin("ob")?
        .args(["diff", "judge", "--verdicts", verdicts])
        .env("OVERBRIDGE_ROOT", dir.path())
        .env("OVERBRIDGE_NAME", "w1")
        .assert()
        .code(code);

    let path = dir.path().join(".overbridge/diff-verdicts/w1.json");
    assert_eq!(std::fs::read_to_string(path).ok().as_deref(), stored);

    Ok(())
}

#[test]
fn a_call_outside_a_workspace_is_refused() -> Res {
    let dir = temp_dir()?;

    Command::cargo_bin("ob")?
        .args(["diff", "blocks"])
        .env("OVERBRIDGE_ROOT", dir.path())
        .env_remove("OVERBRIDGE_NAME")
        .current_dir(dir.path())
        .assert()
        .code(1)
        .stderr("overbridge: not in a workspace\n");

    Ok(())
}
