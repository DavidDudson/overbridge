use std::process::Command;

#[test]
fn find_answers_from_the_files_with_no_server() -> Result<(), std::io::Error> {
    let root = tempfile::tempdir()?;
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta)?;
    std::fs::write(
        meta.join("state.json"),
        r#"{"workspaces":{"alpha":{"repos":{"app":{"branch":"feat/7-login","pr":12}}}}}"#,
    )?;

    let calls: [&[&str]; 2] = [
        &["find", "feat/7", "app"],
        &["find", "--json", "feat/7", "app"],
    ];
    for args in calls {
        let out = Command::new(env!("CARGO_BIN_EXE_ob"))
            .args(args)
            .env("OVERBRIDGE_ROOT", root.path())
            .env("OVERBRIDGE_NO_SERVER", "1")
            .output()?;

        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "{\"query\":\"feat/7 app\",\"total\":1,\"hits\":[{\"kind\":\"claim\",\"ws\":\"alpha\",\"text\":\"app feat/7-login #12\"}]}\n"
        );
    }

    Ok(())
}

#[test]
fn guard_names_a_damaged_state_that_hides_admin_rights() -> Result<(), std::io::Error> {
    let root = tempfile::tempdir()?;
    let meta = root.path().join(".overbridge");
    let folder = root.path().join("alpha");
    std::fs::create_dir_all(&meta)?;
    std::fs::create_dir_all(&folder)?;
    std::fs::write(meta.join("state.json"), r#"{"workspaces":[]}"#)?;

    let out = Command::new(env!("CARGO_BIN_EXE_ob"))
        .args(["guard", "ls"])
        .current_dir(&folder)
        .env("OVERBRIDGE_ROOT", root.path())
        .env("OVERBRIDGE_NAME", "alpha")
        .env("OVERBRIDGE_NO_SERVER", "1")
        .output()?;

    assert!(
        String::from_utf8_lossy(&out.stderr)
            .contains("overbridge: state.json: workspaces is an array, not a mapping")
    );

    Ok(())
}
