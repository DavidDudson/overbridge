//! The inbox gate against a real check process, so the next major release is turned on for it alone.

use std::process::{Command, Output};

use ob_fs::SystemPace;
use ob_fs::inbox::{Event, update};

use crate::support::Fixture;

fn check_with_a_pending_message(held: &str) -> (Fixture, Output) {
    let file = Fixture::new("");
    let message = Event::new("m1".into(), "message", 1, "stop".into(), String::new()).unwrap();
    assert!(update(&file.meta(), "cq", &SystemPace, |_| vec![message]));
    let out = Command::new(env!("CARGO_BIN_EXE_check_child"))
        .args(["app", "--", "true"])
        .current_dir(file.root().join("cq").join("app"))
        .env_remove("CLAUDECODE")
        .env_remove("OVERBRIDGE_CHECK_HOLD")
        .envs(&file.vars)
        .env("OVERBRIDGE_CHECK_HELD", held)
        .env("OVERBRIDGE_NEXT", "1")
        .output()
        .unwrap();

    (file, out)
}

#[test]
fn a_new_check_waits_for_the_message_to_be_acknowledged() {
    let (file, out) = check_with_a_pending_message("");

    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("m1 [message] (unread) stop"));
    assert_eq!(file.history().len(), 0);
}

#[test]
fn a_step_of_a_running_check_is_not_stopped() {
    let (_file, out) = check_with_a_pending_message("1");

    assert_eq!(out.status.code(), Some(0));
}
