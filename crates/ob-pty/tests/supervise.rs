//! The supervisor files: bytes the TypeScript side reads and writes, expiry, and the process-tree lookups.

#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::default_trait_access,
    clippy::unwrap_used,
    reason = "test helpers outside #[test] fns"
)]
use std::fs;

use ob_pty::supervise::{
    Launcher, ProcRow, RelaunchRequest, SessionMode, ancestry, clear_launcher, descendants,
    launcher_path, read_launcher, relaunch_extra, relaunch_request_path, stop_launcher_procs,
    take_relaunch_request, workspace_above, write_launcher, write_relaunch_request,
};
use pretty_assertions::assert_eq;
use rstest::rstest;
use serde_json::json;

#[test]
fn files_are_the_bytes_the_typescript_supervisor_writes() {
    let meta = tempfile::tempdir().expect("tmp");
    write_launcher(meta.path(), "ws1", Launcher { pid: 10, child: 11 }).expect("write");
    let req = RelaunchRequest {
        session: SessionMode::Continue,
        prompt: "hi".into(),
        requested_at_ms: 1_700_000_000_000,
    };
    write_relaunch_request(meta.path(), "ws1", &req).expect("write");

    assert_eq!(
        fs::read_to_string(launcher_path(meta.path(), "ws1")).expect("read"),
        "{\"pid\":10,\"child\":11}\n",
        "launcher"
    );
    assert_eq!(
        fs::read_to_string(relaunch_request_path(meta.path(), "ws1")).expect("read"),
        "{\"session\":\"continue\",\"prompt\":\"hi\",\"requestedAtMs\":1700000000000}\n",
        "request"
    );
}

#[test]
fn launcher_reads_what_typescript_wrote_and_rejects_non_numbers() {
    let meta = tempfile::tempdir().expect("tmp");
    let path = launcher_path(meta.path(), "ws1");
    fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    fs::write(&path, "{\"pid\":7,\"child\":8}\n").expect("write");
    assert_eq!(
        read_launcher(meta.path(), "ws1"),
        Some(Launcher { pid: 7, child: 8 }),
        "valid"
    );

    for bad in [
        "{\"pid\":7}",
        "{\"pid\":\"7\",\"child\":8}",
        "not json",
        "[]",
    ] {
        fs::write(&path, bad).expect("write");
        assert_eq!(read_launcher(meta.path(), "ws1"), None, "{bad}");
    }
}

#[test]
fn clear_removes_only_its_own_launcher() {
    let meta = tempfile::tempdir().expect("tmp");
    write_launcher(meta.path(), "ws1", Launcher { pid: 10, child: 11 }).expect("write");
    clear_launcher(meta.path(), "ws1", 99);
    assert!(
        read_launcher(meta.path(), "ws1").is_some(),
        "a newer supervisor's file stays"
    );
    clear_launcher(meta.path(), "ws1", 10);
    assert!(
        read_launcher(meta.path(), "ws1").is_none(),
        "own file removed"
    );
}

#[rstest]
#[case::fresh_enough(1_700_000_059_999, true)]
#[case::exactly_a_minute(1_700_000_060_000, true)]
#[case::stale(1_700_000_060_001, false)]
#[case::clock_behind_the_writer(1_699_999_999_000, true)]
fn requests_expire_after_a_minute(#[case] now: u64, #[case] taken: bool) {
    let meta = tempfile::tempdir().expect("tmp");
    let req = RelaunchRequest {
        session: SessionMode::Fresh,
        prompt: "p".into(),
        requested_at_ms: 1_700_000_000_000,
    };
    write_relaunch_request(meta.path(), "ws1", &req).expect("write");

    assert_eq!(
        take_relaunch_request(meta.path(), "ws1", now).is_some(),
        taken,
        "taken"
    );
    assert!(
        !relaunch_request_path(meta.path(), "ws1").exists(),
        "the file is consumed either way"
    );
}

#[test]
fn malformed_requests_are_dropped() {
    let meta = tempfile::tempdir().expect("tmp");
    let path = relaunch_request_path(meta.path(), "ws1");
    fs::create_dir_all(path.parent().expect("dir")).expect("mkdir");
    for bad in [
        json!({"session":"other","prompt":"p","requestedAtMs":1}),
        json!({"session":"fresh","requestedAtMs":1}),
        json!({"session":"fresh","prompt":"p"}),
    ] {
        fs::write(&path, bad.to_string()).expect("write");
        assert_eq!(take_relaunch_request(meta.path(), "ws1", 2), None, "{bad}");
    }
}

#[test]
fn relaunch_argv_puts_the_prompt_after_the_separator() {
    let mk = |session| RelaunchRequest {
        session,
        prompt: "go".into(),
        requested_at_ms: 0,
    };
    assert_eq!(
        relaunch_extra(&mk(SessionMode::Continue)),
        ["--continue", "--", "go"],
        "continue"
    );
    assert_eq!(
        relaunch_extra(&mk(SessionMode::Fresh)),
        ["--", "go"],
        "fresh"
    );
}

#[test]
fn ancestry_stops_at_init_loops_and_the_step_cap() {
    let parents = |pid: u32| match pid {
        30 => Some(20),
        20 => Some(10),
        10 => Some(1),
        _ => None,
    };
    assert_eq!(ancestry(30, parents), [30, 20, 10], "stops before pid 1");
    assert_eq!(
        ancestry(5, |pid| Some(if pid == 5 { 6 } else { 5 })),
        [5, 6],
        "a loop ends the walk"
    );
    assert_eq!(ancestry(1000, |pid| Some(pid + 1)).len(), 64, "capped");
    assert_eq!(ancestry(0, parents), Vec::<u32>::new(), "pid 0");
}

#[test]
fn descendants_are_nearest_first_and_ignore_cycles() {
    let procs = [
        ProcRow { pid: 2, ppid: 1 },
        ProcRow { pid: 3, ppid: 2 },
        ProcRow { pid: 4, ppid: 2 },
        ProcRow { pid: 5, ppid: 3 },
        ProcRow { pid: 9, ppid: 8 },
        ProcRow { pid: 2, ppid: 5 },
    ];
    assert_eq!(descendants(2, &procs), [3, 4, 5], "tree below 2");
    assert_eq!(descendants(7, &procs), Vec::<u32>::new(), "leaf");
}

#[test]
fn workspace_above_finds_the_supervisor_in_the_chain() {
    let launchers = [
        ("a".to_owned(), Launcher { pid: 10, child: 11 }),
        ("b".to_owned(), Launcher { pid: 20, child: 21 }),
    ];
    assert_eq!(
        workspace_above(&[30, 20, 1], &launchers),
        Some("b"),
        "under b"
    );
    assert_eq!(workspace_above(&[30, 31], &launchers), None, "under none");
}

#[test]
fn stop_signals_the_supervisor_before_the_agent_and_only_the_living() {
    let meta = tempfile::tempdir().expect("tmp");
    write_launcher(meta.path(), "ws1", Launcher { pid: 10, child: 11 }).expect("write");
    let mut killed = Vec::new();
    let pids = stop_launcher_procs(
        meta.path(),
        "ws1",
        |candidate| candidate != 11,
        |candidate| killed.push(candidate),
    );
    assert_eq!((pids, killed), (vec![10], vec![10]), "dead agent skipped");
    assert!(
        stop_launcher_procs(meta.path(), "none", |_| true, |_| {}).is_empty(),
        "no launcher file"
    );
}
