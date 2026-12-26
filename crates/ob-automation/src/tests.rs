use std::fs;
use std::thread;

use ob_ids::WorkspaceName;
use ob_units::{ByteSize, Bytes, Millis};
use pretty_assertions::assert_eq;
use rstest::rstest;
use tempfile::TempDir;

use super::*;
use crate::entry::now;

// Before any file's real mtime, which bounds the times in it.
const START: u64 = 1_000_000_000_000;

fn log() -> (TempDir, Log) {
    let dir = tempfile::tempdir().unwrap();
    let log = Log::new(dir.path(), AutomationSection::default());
    (dir, log)
}

fn record(action: &'static str, outcome: Outcome, reason: &'static str) -> Record<'static> {
    Record {
        trigger: "watch",
        action,
        outcome,
        workspace: None,
        repo: None,
        target: None,
        reason,
    }
}

fn stamp(second: u64) -> u64 {
    START.saturating_add(second.saturating_mul(1000))
}

fn at(second: u64) -> Millis {
    Millis::from(stamp(second))
}

fn all(log: &Log, query: &Query) -> Vec<Entry> {
    log.page_at(query, at(100)).entries
}

fn actions(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|entry| entry.action.as_str()).collect()
}

/// Three entries a second apart: a merge in `a`, a failed wake, a skipped sweep.
fn three() -> (TempDir, Log) {
    let (dir, log) = log();
    let ws: WorkspaceName = "a".parse().unwrap();
    let merge = Record {
        workspace: Some(&ws),
        ..record("merge", Outcome::Done, "green")
    };
    log.record_at(&merge, at(1));
    log.record_at(&record("wake", Outcome::Failed, "no session"), at(2));
    log.record_at(&record("sweep", Outcome::Skipped, "busy"), at(3));
    (dir, log)
}

#[rstest]
#[case::everything(Query::default(), &["sweep", "wake", "merge"])]
#[case::workspace(Query { workspace: Some("a".to_owned()), ..Query::default() }, &["merge"])]
#[case::action(Query { action: Some("wake".to_owned()), ..Query::default() }, &["wake"])]
#[case::outcome(Query { outcome: Some(Outcome::Skipped), ..Query::default() }, &["sweep"])]
#[case::since(Query { since: Some(at(2)), ..Query::default() }, &["sweep", "wake"])]
#[case::until(Query { until: Some(at(2)), ..Query::default() }, &["wake", "merge"])]
fn a_query_narrows_newest_first(#[case] query: Query, #[case] want: &[&str]) {
    let (_dir, log) = three();

    assert_eq!(actions(&all(&log, &query)), want);
}

#[test]
fn pages_walk_every_entry_once() {
    let (_dir, log) = three();
    let first = log.page_at(
        &Query {
            limit: Some(2),
            ..Query::default()
        },
        at(100),
    );
    let cursor = first.next.as_ref().map(ToString::to_string).unwrap();
    let rest = log.page_at(
        &Query {
            limit: Some(2),
            cursor: Some(cursor.parse().unwrap()),
            ..Query::default()
        },
        at(100),
    );

    assert_eq!(
        (actions(&first.entries), actions(&rest.entries), rest.next),
        (vec!["sweep", "wake"], vec!["merge"], None)
    );
}

#[test]
fn identical_scans_collapse_until_something_else_happens() {
    let (_dir, log) = log();
    let scan = record("scan", Outcome::NoOp, "nothing new");
    for second in 1..=3 {
        log.record_at(&scan, at(second));
    }
    log.record_at(&record("scan", Outcome::Done, "woke one"), at(4));
    log.record_at(&scan, at(5));

    let got: Vec<_> = all(&log, &Query::default())
        .into_iter()
        .map(|entry| (entry.outcome, entry.first, entry.at, entry.count))
        .collect();

    assert_eq!(
        got,
        vec![
            (Outcome::NoOp, Some(stamp(5)), stamp(5), Some(1)),
            (Outcome::Done, None, stamp(4), None),
            (Outcome::NoOp, Some(stamp(1)), stamp(3), Some(3)),
        ]
    );
}

#[test]
fn a_run_stays_where_it_began() {
    let (_dir, log) = log();
    let scan = record("scan", Outcome::NoOp, "nothing new");
    log.record_at(&scan, at(1));
    log.record_at(&record("merge", Outcome::Done, "green"), at(2));
    log.record_at(&scan, at(3));
    let until = Query {
        until: Some(at(1)),
        ..Query::default()
    };

    assert_eq!(
        (
            actions(&all(&log, &Query::default())),
            actions(&all(&log, &until))
        ),
        (vec!["merge", "scan"], vec!["scan"])
    );
}

#[test]
fn a_flood_of_scans_stays_bounded_and_leaves_actions() {
    let dir = tempfile::tempdir().unwrap();
    let limits = AutomationSection {
        max_size: ByteSize::from(Bytes::from(16_384)),
        ..AutomationSection::default()
    };
    let log = Log::new(dir.path(), limits);
    log.record_at(&record("merge", Outcome::Done, "green"), at(1));
    let reasons = ["a", "b"];
    for turn in 0..400 {
        log.record_at(&record("scan", Outcome::NoOp, reasons[turn % 2]), at(2));
    }

    let held: u64 = fs::read_dir(dir.path().join("automation"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|file| file.file_name().to_string_lossy().ends_with(".jsonl"))
        .map(|file| file.metadata().unwrap().len())
        .sum();
    let merges = all(
        &log,
        &Query {
            action: Some("merge".to_owned()),
            ..Query::default()
        },
    );

    assert!(held <= 16_384, "{held} bytes held");
    assert_eq!(merges.len(), 1);
}

#[test]
fn an_entry_past_retention_is_not_read() {
    let (_dir, log) = log();
    log.record_at(&record("merge", Outcome::Done, "green"), at(0));
    let month_later = at(2_678_400);

    assert_eq!(log.page_at(&Query::default(), month_later).entries, []);
}

#[test]
fn secrets_are_blanked_before_they_are_stored() {
    let (dir, log) = log();
    let token = "ghp_0123456789abcdefghijklmnopqrstuvwxyz";
    log.record_at(
        &Record {
            target: Some(token),
            ..record("push", Outcome::Failed, token)
        },
        at(1),
    );

    let stored = fs::read_to_string(dir.path().join("automation/events.0000000001.jsonl")).unwrap();

    assert!(!stored.contains(token), "{stored}");
}

#[test]
fn a_log_that_cannot_be_written_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("automation"), "a file").unwrap();
    let log = Log::new(dir.path(), AutomationSection::default());

    log.record(&record("merge", Outcome::Done, "green"));
    log.record(&record("scan", Outcome::NoOp, "none"));

    assert_eq!(log.page(&Query::default()).entries, []);
}

#[test]
fn concurrent_writers_lose_nothing() {
    let (_dir, log) = log();
    let hundred = || {
        for _ in 0..100 {
            log.record(&record("merge", Outcome::Done, "green"));
        }
    };
    thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(hundred);
        }
    });
    let query = Query {
        limit: Some(500),
        since: now().checked_sub(Millis::from(60_000)),
        ..Query::default()
    };

    assert_eq!(log.page(&query).entries.len(), 400);
}

#[test]
fn a_cursor_no_page_gave_is_refused() {
    assert_eq!("yesterday".parse::<Cursor>(), Err(CursorError));
}
