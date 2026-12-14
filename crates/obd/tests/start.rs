//! The binary's start rules, end to end.

use assert_cmd::Command;

#[test]
fn a_start_while_a_live_process_holds_the_pid_file_exits_zero_and_leaves_it() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap();
    // pid 1 is always alive
    std::fs::write(meta.join("obd.pid"), "1").unwrap();

    Command::cargo_bin("obd")
        .unwrap()
        .arg("serve")
        .env("OVERBRIDGE_ROOT", root.path())
        .assert()
        .success();

    assert_eq!(std::fs::read_to_string(meta.join("obd.pid")).unwrap(), "1");
    assert!(!meta.join("obd.sock").exists());
}
