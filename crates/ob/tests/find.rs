use std::process::Command;

#[test]
fn find_answers_from_the_files_with_no_server() -> Result<(), std::io::Error> {
    let root = tempfile::tempdir()?;
    let meta = root.path().join(".overbridge");
    std::fs::create_dir(&meta)?;
    std::fs::write(
        meta.join("state.json"),
        r#"{"workspaces":{"alpha":{"repos":{"app":{"branch":"feat/7-login","pr":12}}}}}"#,
    )?;

    let out = Command::new(env!("CARGO_BIN_EXE_ob"))
        .args(["find", "feat/7", "app"])
        .env("OVERBRIDGE_ROOT", root.path())
        .env("OVERBRIDGE_NO_SERVER", "1")
        .output()?;

    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "{\"query\":\"feat/7 app\",\"total\":1,\"hits\":[{\"kind\":\"claim\",\"ws\":\"alpha\",\"text\":\"app feat/7-login #12\"}]}\n"
    );

    Ok(())
}
