//! An agent's check end to end: it queues like any other, and a detached holder drops when its files changed or settles the wake that awaits it.

use crate::flow::Flow as _;
use crate::support::Fixture;
use ob_check::Exit;
use ob_checkq::wake::{self, Check, Outcome};
use pretty_assertions::assert_eq;

/// A queued-at far in the future, so a holder's wait never runs out of its own time.
const LATER_MS: i64 = 4_102_444_800_000;

fn script(file: &Fixture, name: &str, body: &str) -> String {
    file.script(name, body);

    format!("../../scripts/{name}")
}

/// The stamp the one pass in the store was recorded under.
fn recorded_stamp(file: &Fixture) -> String {
    let store: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(file.meta().join("check-passes.json")).unwrap(),
    )
    .unwrap();
    let only = store.as_object().unwrap().values().next().unwrap();

    only["tree"].as_str().unwrap().to_owned()
}

fn hold(stamp: &str) -> String {
    format!(r#"{{"queuedAtMs":{LATER_MS},"stamp":"{stamp}","passDir":""}}"#)
}

#[test]
fn an_agent_run_with_a_free_queue_runs_the_command() {
    let file = Fixture::new("").with_var("CLAUDECODE", "1");
    let path = script(
        &file,
        "free.sh",
        "echo ran >> ../../scripts/free.count\nexit 0",
    );
    let res = file.check(&["--", "sh", &path]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(file.runs("free.count"), 1);
    assert_eq!(file.tickets(), Vec::<String>::new());
}

#[test]
fn a_holder_whose_files_changed_is_dropped_without_running() {
    let file = Fixture::new("").with_var("OVERBRIDGE_CHECK_HOLD", &hold("stale"));
    let path = script(
        &file,
        "stale.sh",
        "echo ran >> ../../scripts/stale.count\nexit 0",
    );
    let res = file.check(&["--", "sh", &path]);

    assert_eq!(res.exit, Exit::Code(75));
    assert!(
        res.said("files changed since this check was queued, so it is dropped without running")
    );
    assert_eq!(file.runs("stale.count"), 0);
    assert_eq!(file.tickets(), Vec::<String>::new());
}

#[test]
fn a_holder_is_not_held_to_the_scope_rule_its_parent_already_applied() {
    let file = Fixture::new("").with_var("OVERBRIDGE_CHECK_HOLD", &hold("stale"));
    let res = file.check(&["--", "cargo", "test", "--workspace"]);

    assert!(
        res.said("files changed since this check was queued"),
        "{:?}",
        res.log
    );
}

#[test]
fn a_holder_settles_the_wake_that_awaits_its_result() {
    let plain = Fixture::new("");
    let path = script(&plain, "wake.sh", "exit 3");
    let command = format!("sh {path}");
    let seed = script(&plain, "seed.sh", "exit 0");

    plain.check(&["--", "sh", &seed]);
    let stamp = recorded_stamp(&plain);

    std::fs::remove_file(plain.meta().join("check-passes.json")).unwrap();
    let file = plain.with_var("OVERBRIDGE_CHECK_HOLD", &hold(&stamp));
    let awaited = Check {
        repo: "app".to_owned(),
        command,
        stamp,
        pass_dir: String::new(),
    };

    assert!(wake::register(&file.meta(), "cq", "b1", &awaited, 1));
    let res = file.check(&["--", "sh", &path]);
    let settled = wake::read(&file.meta(), "cq");
    let entry = settled
        .batches
        .first()
        .and_then(|batch| batch.entries.first())
        .unwrap();
    let result = entry.result.as_ref().unwrap();

    assert_eq!(res.exit, Exit::Code(3));
    assert_eq!((result.exit, result.outcome), (3, Outcome::Failed));
}

/// The one wake entry's outcome, or none while it still awaits a result.
fn outcome_of(file: &Fixture) -> Option<Outcome> {
    wake::read(&file.meta(), "cq")
        .batches
        .first()
        .and_then(|batch| batch.entries.first())
        .and_then(|entry| entry.result.as_ref())
        .map(|result| result.outcome)
}

fn await_in_wake(file: &Fixture, command: String, stamp: String) {
    let awaited = Check {
        repo: "app".to_owned(),
        command,
        stamp,
        pass_dir: String::new(),
    };

    assert!(wake::register(&file.meta(), "cq", "b1", &awaited, 1));
}

#[test]
fn a_holder_that_finds_the_check_already_passed_settles_the_wake() {
    let plain = Fixture::new("");
    let path = script(&plain, "done.sh", "exit 0");

    plain.check(&["--", "sh", &path]);
    let stamp = recorded_stamp(&plain);
    let file = plain.with_var("OVERBRIDGE_CHECK_HOLD", &hold(&stamp));

    await_in_wake(&file, format!("sh {path}"), stamp);
    let res = file.check(&["--", "sh", &path]);

    assert_eq!(res.exit, Exit::Code(0));
    assert_eq!(outcome_of(&file), Some(Outcome::Passed));
}

#[test]
fn a_holder_keeps_its_place_past_wait_seconds() {
    let file = Fixture::new("  wait-seconds: 1\n  max-parallel: 1\n");
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    // a running ticket held by a process that ends after the holder's wait-seconds
    let mut other = std::process::Command::new("sleep")
        .arg("1.5")
        .spawn()
        .unwrap();
    let pid = other.id();
    std::fs::write(
        queue.join(format!("{:015}-{pid}.json", 1)),
        format!(
            r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
        ),
    )
    .unwrap();
    let ten_seconds_ago = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis()
        - 10_000;
    let file = file.with_var(
        "OVERBRIDGE_CHECK_HOLD",
        &format!(r#"{{"queuedAtMs":{ten_seconds_ago},"stamp":"any","passDir":""}}"#),
    );
    let ended = std::thread::spawn(move || other.wait().unwrap());
    let res = file.check(&["--", "true"]);

    ended.join().unwrap();
    // it reaches its turn, where the made-up stamp drops it, instead of giving up in the queue
    assert!(res.said("files changed since this check was queued"));
}

#[test]
fn a_detached_dir_check_hands_the_holder_the_resolved_folder() {
    let file = Fixture::new("  wait-seconds: 1\n  max-parallel: 1\n").with_var("CLAUDECODE", "1");
    let sub = file.root().join("cq/app/sub");
    std::fs::create_dir_all(&sub).unwrap();
    let queue = file.meta().join("check-queue");
    std::fs::create_dir_all(&queue).unwrap();
    let pid = std::process::id();
    std::fs::write(
        queue.join(format!("{:015}-{pid}.json", 1)),
        format!(
            r#"{{"pid":{pid},"ws":"other","repo":"app","command":"busy","queuedAtMs":1,"runPid":{pid},"runningSinceMs":1}}"#
        ),
    )
    .unwrap();
    // the holder is a script that writes its arguments to a pipe the test reads
    let pipe = file.root().join("scripts/argv");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let holder = file.script("holder.sh", &format!("echo \"$@\" > {}\n", pipe.display()));
    let file = file.with_var("OVERBRIDGE_SELF", &format!("sh {}", holder.display()));
    let res = file.check(&["--dir", "sub", "--", "true"]);

    assert_eq!(res.exit, Exit::Code(75));
    let argv = std::fs::read_to_string(&pipe).unwrap();
    assert!(
        argv.contains(&format!("--dir {} ", sub.display())),
        "{argv}"
    );
}
