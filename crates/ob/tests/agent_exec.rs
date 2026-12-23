//! `ob agent-exec` through the binary: one agent per workspace at a time.

#![allow(clippy::expect_used, reason = "a test helper that cannot go on has failed")]

use std::io::{BufRead as _, BufReader, Read as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};

fn agent(root: &Path, script: &str) -> Child {
    Command::new(env!("CARGO_BIN_EXE_ob"))
        .args(["agent-exec", "w", "--", "sh", "-c", script])
        .env("OVERBRIDGE_ROOT", root)
        .env("HOME", root)
        .env_remove("CLAUDE_CONFIG_DIR")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("ob starts")
}

fn line(from: &mut impl std::io::Read) -> String {
    let mut text = String::new();
    BufReader::new(from).read_line(&mut text).expect("a line");
    text
}

#[test]
fn a_second_agent_waits_for_the_first_to_exit() {
    let root = tempfile::tempdir().expect("temp dir");
    let mut first = agent(root.path(), "echo up; read _");
    assert_eq!(line(first.stdout.as_mut().expect("stdout")), "up\n");

    let mut second = agent(root.path(), "echo second");
    assert_eq!(
        line(second.stderr.as_mut().expect("stderr")),
        "overbridge: w's agent is already running; waiting for it to exit\n"
    );
    assert!(second.try_wait().expect("status").is_none());

    drop(first.stdin.take());
    first.wait().expect("first ends");
    let mut out = String::new();
    second
        .stdout
        .take()
        .expect("stdout")
        .read_to_string(&mut out)
        .expect("output");
    assert_eq!(out, "second\n");
    assert!(second.wait().expect("second ends").success());
}
