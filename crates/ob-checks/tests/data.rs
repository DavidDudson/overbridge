#![expect(clippy::panic, reason = "a test fails by panicking")]

use std::fs;
use std::path::Path;

use ob_checks::{Criteria, Disk, Move, Source as _, Tool, filter_checks};
use pretty_assertions::assert_eq;
use tempfile::TempDir;

fn write(path: &Path, text: &str) {
    let folder = path.parent().unwrap_or(path);
    fs::create_dir_all(folder).unwrap_or_else(|err| panic!("{err}"));
    fs::write(path, text).unwrap_or_else(|err| panic!("{err}"));
}

fn temp() -> TempDir {
    TempDir::new().unwrap_or_else(|err| panic!("{err}"))
}

fn disk(dir: &TempDir) -> Disk {
    Disk::new(dir.path().to_owned(), Box::new(|pid| pid != 9))
}

fn check(at: u64, command: &str, exit: u8) -> String {
    format!(
        r#"{{"kind":"check","at":{at},"repo":"app","command":"{command}","cls":"test","queuedMs":0,"runMs":10,"exit":{exit}}}"#
    )
}

fn history() -> TempDir {
    let dir = temp();
    let lines = [
        r#"{"kind":"claude","at":100,"event":"PreToolUse","tool":"Bash","id":"a","label":"cargo test"}"#.to_owned(),
        check(150, "t", 1),
        r#"{"kind":"claude","at":200,"event":"PostToolUse","tool":"Bash","id":"a"}"#.to_owned(),
        r#"{"kind":"context","at":210,"calls":[{"id":"a","added":42}]}"#.to_owned(),
        check(400, "t", 0),
    ];
    write(&dir.path().join("history/ws.jsonl"), &lines.join("\n"));

    dir
}

#[test]
fn check_runs_are_newest_first_with_the_context_of_their_bash_call() {
    let dir = history();

    let runs = disk(&dir).checks(0, 1_000);

    let got: Vec<(u64, Option<i64>)> = runs
        .iter()
        .map(|run| (run.record.at, run.ctx.and_then(|ctx| ctx.added)))
        .collect();
    assert_eq!(got, vec![(400, None), (150, Some(42))]);
}

#[test]
fn a_retried_run_is_one_whose_command_ran_again() {
    let dir = history();
    let runs = disk(&dir).checks(0, 1_000);

    let kept = filter_checks(
        &runs,
        &Criteria {
            retried: true,
            ..Criteria::default()
        },
    );

    let got: Vec<u64> = kept.iter().map(|run| run.record.at).collect();
    assert_eq!(got, vec![150]);
}

#[test]
fn calls_come_from_every_workspace_history() {
    let dir = history();

    let calls = disk(&dir).calls(Tool::Bash, 0, 1_000);

    let got: Vec<(&str, f64, Option<f64>)> = calls
        .iter()
        .map(|call| (call.ws.as_str(), call.start, call.end))
        .collect();
    assert_eq!(got, vec![("ws", 100.0, Some(200.0))]);
}

fn queue() -> TempDir {
    let dir = temp();

    for (pid, queued) in [(1, 10), (2, 20), (9, 5)] {
        write(
            &dir.path()
                .join(format!("check-queue/{queued:015}-{pid}.json")),
            &format!(
                r#"{{"pid":{pid},"ws":"ws","repo":"app","command":"c","queuedAtMs":{queued},"rank":0}}"#
            ),
        );
    }

    dir
}

fn order(disk: &mut Disk) -> Vec<i64> {
    disk.queue(100)
        .rows
        .iter()
        .map(|row| row.ticket.pid)
        .collect()
}

#[test]
fn a_move_reorders_the_live_tickets() {
    let dir = queue();
    let mut disk = disk(&dir);

    let moved = disk.move_check("000000000000020-2.json", Move::Up);

    assert!(moved.is_ok(), "{moved:?}");
    assert_eq!(order(&mut disk), vec![2, 1]);
}

#[test]
fn a_bad_order_file_blocks_moves_and_says_why() {
    let dir = queue();
    write(&dir.path().join("check-queue/order.state"), "nope");
    let mut disk = disk(&dir);

    let moved = disk.move_check("000000000000020-2.json", Move::Up);

    let why = moved
        .map_err(|err| err.to_string())
        .err()
        .unwrap_or_default();
    assert!(
        why.starts_with("error: could not save the queue order: "),
        "{why}"
    );
    assert!(why.contains("is not valid"), "{why}");
    let fault = disk.queue(100).fault.unwrap_or_default();
    assert!(fault.contains("moves are ignored"), "{fault}");
}

#[test]
fn a_workspaces_checks_are_its_live_tickets_and_its_last_four_runs() {
    let dir = queue();
    let lines: Vec<String> = [100, 200, 300, 400, 500].map(|at| check(at, "t", 0)).into();
    write(&dir.path().join("history/ws.jsonl"), &lines.join("\n"));
    let mut disk = disk(&dir);

    let own = disk.ws_checks("ws", 100);
    let other = disk.ws_checks("other", 100);

    let queued: Vec<u64> = own.checks.iter().map(|check| check.queued_at_ms).collect();
    let ended: Vec<u64> = own.recent.iter().map(|run| run.ended_at_ms).collect();
    assert_eq!(queued, vec![10, 20]);
    assert_eq!(ended, vec![500, 400, 300, 200]);
    assert_eq!((other.checks.len(), other.recent.len()), (0, 0));
}
