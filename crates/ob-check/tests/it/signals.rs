//! Stop signals against a real check process: the `check_child` binary runs the flow and is sent TERM or INT.

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use crate::support::Fixture;

/// Wait up to ten seconds for `done`; false when it never held.
fn wait_for(mut done: impl FnMut() -> bool) -> bool {
    for _ in 0..400 {
        if done() {
            return true;
        }
        std::thread::park_timeout(Duration::from_millis(25));
    }

    done()
}

fn spawn(file: &Fixture, grace_ms: &str, args: &[&str]) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_check_child"));
    cmd.args(args)
        .current_dir(file.root().join("cq").join("app"))
        .env_remove("CLAUDECODE")
        .env_remove("OVERBRIDGE_CHECK_HOLD")
        .env_remove("OVERBRIDGE_CHECK_HELD")
        .env("OVERBRIDGE_CHECK_KILL_GRACE_MS", grace_ms)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    cmd.envs(&file.vars);

    cmd.spawn().unwrap()
}

fn signal(child: &Child, name: &str) {
    let status = Command::new("kill")
        .arg(format!("-{name}"))
        .arg(child.id().to_string())
        .status()
        .unwrap();
    assert!(status.success(), "kill -{name}");
}

fn running(file: &Fixture) -> bool {
    std::fs::read_dir(file.meta().join("check-queue")).is_ok_and(|rd| {
        rd.filter_map(Result::ok).any(|error| {
            std::fs::read_to_string(error.path()).is_ok_and(|item| item.contains("\"runPid\""))
        })
    })
}

/// The exit code of `child`, which must end within the wait: a run that is not killed would sleep for 30 seconds.
fn exit_code(child: &mut Child) -> Option<i32> {
    let mut code = None;
    wait_for(|| {
        child.try_wait().unwrap().is_some_and(|status| {
            code = status.code();
            true
        })
    });

    code
}

fn exists(path: &Path) -> bool {
    path.exists()
}

fn killed_record(file: &Fixture, exit: i64) {
    let last = file.history().pop().unwrap();
    assert_eq!(last["kind"], "check");
    assert_eq!(last["exit"], exit);
    assert_eq!(last["killed"], true);
}

#[test]
fn term_kills_the_group_and_records_the_run() {
    let file = Fixture::new("");
    let marker = file.root().join("scripts").join("term.started");
    let script = file.script(
        "term.sh",
        &format!("touch {}\nsleep 30\n", marker.display()),
    );
    let mut child = spawn(&file, "1000", &["--", "sh", script.to_str().unwrap()]);

    assert!(wait_for(|| exists(&marker) && running(&file)));
    signal(&child, "TERM");

    assert_eq!(exit_code(&mut child), Some(143));
    assert_eq!(file.tickets(), Vec::<String>::new());
    killed_record(&file, 143);
}

#[test]
fn a_run_that_ignores_term_keeps_its_ticket_until_kill() {
    let file = Fixture::new("");
    let marker = file.root().join("scripts").join("stubborn.started");
    let got = file.root().join("scripts").join("stubborn.term");
    let script = file.script(
        "stubborn.sh",
        &format!(
            "trap \"touch {}\" TERM\ntouch {}\nwhile :; do sleep 30 & wait $!; done\n",
            got.display(),
            marker.display()
        ),
    );
    let mut child = spawn(&file, "1500", &["--", "sh", script.to_str().unwrap()]);

    assert!(wait_for(|| exists(&marker) && running(&file)));
    signal(&child, "TERM");
    assert!(wait_for(|| exists(&got)));
    assert_eq!(
        file.history().len(),
        0,
        "no record before the group is gone"
    );
    assert_eq!(
        file.tickets().len(),
        1,
        "the ticket stays while the group lives"
    );

    assert_eq!(exit_code(&mut child), Some(143));
    assert_eq!(file.tickets(), Vec::<String>::new());
    killed_record(&file, 143);
}

#[test]
fn term_kills_a_child_that_left_the_group() {
    let file = Fixture::new("");
    let report = file.root().join("probe");
    if ob_checkq::cgroup::scoped(&["true".to_owned()], &report).is_none() {
        return;
    }
    let marker = file.root().join("scripts").join("setsid.pid");
    let script = file.script(
        "setsid.sh",
        &format!(
            "setsid sleep 30 >/dev/null 2>&1 &\necho $! > {}\nsleep 30\n",
            marker.display()
        ),
    );
    let mut child = spawn(&file, "1000", &["--", "sh", script.to_str().unwrap()]);
    let pid = || std::fs::read_to_string(&marker).unwrap_or_default();

    assert!(wait_for(|| pid().ends_with('\n') && running(&file)));
    signal(&child, "TERM");

    assert_eq!(exit_code(&mut child), Some(143));
    let stat = format!("/proc/{}/stat", pid().trim());
    assert!(wait_for(|| {
        std::fs::read_to_string(&stat).map_or(true, |text| text.contains(") Z "))
    }));
}

#[test]
fn a_signal_while_queued_leaves_the_queue() {
    let file = Fixture::new("  wait-seconds: 30\n  max-parallel: 1\n");
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    let pid = std::process::id();
    let holder = format!(
        r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
    );
    let held = queue.join(format!("{:015}-{pid}.json", 1));
    std::fs::write(&held, holder).unwrap();
    let mut child = spawn(&file, "1000", &["--", "true"]);

    assert!(wait_for(|| file.tickets().len() == 2));
    signal(&child, "INT");

    assert_eq!(exit_code(&mut child), Some(130));
    assert_eq!(file.tickets().len(), 1, "only the holder's ticket is left");
    killed_record(&file, 130);
}
