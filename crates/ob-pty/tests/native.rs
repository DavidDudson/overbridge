//! The real backend, against `sh` (never an agent): environment, cwd, exit code, input, process group.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::default_trait_access,
    clippy::unwrap_used,
    reason = "test helpers outside #[test] fns"
)]
use std::collections::BTreeMap;
use std::time::Duration;

use ob_pty::{Event, ExitInfo, NativePty, Session, Signal, Size, SpawnSpec};

fn sh(script: &str, env: &[(&str, &str)], cwd: &std::path::Path) -> SpawnSpec {
    SpawnSpec {
        argv: vec!["sh".into(), "-c".into(), script.into()],
        env: env
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect::<BTreeMap<_, _>>(),
        cwd: cwd.to_path_buf(),
    }
}

fn run_to_end(session: &Session) -> (String, ExitInfo) {
    let attached = session.attach();
    let mut text = String::from_utf8_lossy(&attached.replay).into_owned();
    loop {
        match attached
            .events
            .recv_timeout(Duration::from_secs(20))
            .expect("event before the deadline")
        {
            Event::Output(bytes) => text.push_str(&String::from_utf8_lossy(&bytes)),
            Event::Exit(info) => return (text, info),
        }
    }
}

#[test]
fn runs_in_a_terminal_with_the_spec_env_cwd_and_reports_the_exit_code() {
    let dir = tempfile::tempdir().expect("tmp");
    let spec = sh(
        "test -t 0 && echo tty; echo \"v=$OB_PTY_T\"; pwd; exit 3",
        &[("OB_PTY_T", "hello")],
        dir.path(),
    );
    let session = Session::start(&NativePty, &spec, Size::default(), 4096).expect("starts");
    let (text, info) = run_to_end(&session);

    assert_eq!(
        info,
        ExitInfo {
            code: Some(3),
            signal: None
        },
        "exit info"
    );
    assert!(text.contains("tty"), "stdin is a terminal: {text:?}");
    assert!(text.contains("v=hello"), "spec env applied: {text:?}");
    let want = dir.path().canonicalize().expect("canon");
    assert!(
        text.contains(want.to_str().expect("utf8")),
        "cwd applied: {text:?}"
    );
}

#[test]
fn keystrokes_reach_the_child_and_term_ends_its_whole_group() {
    let dir = tempfile::tempdir().expect("tmp");
    // the terminal closes only when every holder is gone, so the grandchild `sleep` ending is what ends the stream
    let spec = sh(
        "sh -c 'read line; echo got:$line; sleep 60'; echo after",
        &[],
        dir.path(),
    );
    let session = Session::start(&NativePty, &spec, Size::default(), 4096).expect("starts");
    session.write(b"ping\n").expect("write");
    let attached = session.attach();
    let mut seen = String::from_utf8_lossy(&attached.replay).into_owned();
    while !seen.contains("got:ping") {
        if let Event::Output(bytes) = attached
            .events
            .recv_timeout(Duration::from_secs(20))
            .expect("output")
        {
            seen.push_str(&String::from_utf8_lossy(&bytes));
        }
    }
    session.signal(Signal::Term).expect("term");
    let (_, info) = run_to_end(&session);

    assert!(
        info.code != Some(0) || info.signal.is_some(),
        "ended by the signal: {info:?}"
    );
}

#[test]
fn a_program_that_does_not_exist_is_a_spawn_error() {
    let spec = SpawnSpec {
        argv: vec!["/no/such/ob-pty-program".into()],
        env: BTreeMap::new(),
        cwd: "/".into(),
    };
    let err = Session::start(&NativePty, &spec, Size::default(), 16)
        .err()
        .expect("fails");

    assert!(err.to_string().contains("/no/such/ob-pty-program"), "{err}");
}
