#![expect(clippy::unwrap_used, reason = "a test fails by panicking")]
#![expect(
    clippy::result_large_err,
    reason = "rusqlite's row closures return its error"
)]

use std::fs::{self, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::time::SystemTime;

use ob_analytics::{Clicked, Source, Store, Total, backup_path, path};
use pretty_assertions::assert_eq;

fn job(name: &str, at: u64, outcome: &str) -> String {
    format!(
        "{{\"kind\":\"job\",\"at\":{at},\"job\":\"{name}\",\"ms\":5,\"outcome\":\"{outcome}\"}}\n"
    )
}

fn append(log: &Path, text: &str) {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
}

fn total(name: &str, count: i64, errors: i64, ms: f64) -> Total {
    Total {
        name: name.to_owned(),
        count,
        errors,
        ms,
    }
}

#[test]
fn a_reopened_database_takes_only_the_new_complete_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (db, log) = (path(dir.path()), dir.path().join("server.jsonl"));
    let half = job("b", 3000, "error");
    let (head, tail) = half.split_at(10);
    append(&log, &job("a", 1000, "ok"));
    append(&log, head);
    assert_eq!(
        Store::open(&db)
            .unwrap()
            .ingest(&Source::Jobs, &log)
            .unwrap(),
        1
    );

    append(&log, tail);
    let mut store = Store::open(&db).unwrap();

    assert_eq!(store.ingest(&Source::Jobs, &log).unwrap(), 1);
    assert_eq!(store.ingest(&Source::Jobs, &log).unwrap(), 0);
    assert_eq!(
        store.summary().unwrap().jobs,
        [total("a", 1, 0, 5.0), total("b", 1, 1, 5.0)]
    );
    assert_eq!(
        fs::metadata(&db).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn a_rewritten_log_adds_only_what_followed_the_last_row() {
    let cases = [
        ("the last row survives the trim", vec!["b", "c"], 1),
        ("the last row was trimmed away", vec!["c", "d"], 2),
    ];
    for (case, rewritten, added) in cases {
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("server.jsonl");
        let mut store = Store::open(&path(dir.path())).unwrap();
        let line = |name: &str| job(name, u64::from(name.as_bytes()[0]), "ok");
        append(&log, &format!("{}{}", line("a"), line("b")));
        store.ingest(&Source::Jobs, &log).unwrap();

        let text: String = rewritten.iter().map(|name| line(name)).collect();
        fs::write(&log, text).unwrap();

        assert_eq!(store.ingest(&Source::Jobs, &log).unwrap(), added, "{case}");
    }
}

#[test]
fn a_call_row_is_counted_under_its_command() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("calls.jsonl");
    append(
        &log,
        "not json\n{\"kind\":\"call\",\"at\":1000,\"ms\":7,\"surface\":\"cli\",\"caller\":\"agent\",\"cmd\":[\"pr\",\"context\"],\"flags\":[],\"argc\":2,\"outcome\":\"timeout\"}\n",
    );
    let mut store = Store::open(&path(dir.path())).unwrap();

    store.ingest(&Source::Calls, &log).unwrap();

    assert_eq!(
        store.summary().unwrap().calls,
        [total("pr context", 1, 1, 7.0)]
    );
}

#[test]
fn a_click_is_counted_per_control_screen_and_input_after_its_raw_row_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("clicks.jsonl");
    let click = |id: &str, input: &str| {
        format!("{{\"at\":1000,\"id\":\"{id}\",\"screen\":\"work\",\"input\":\"{input}\"}}\n")
    };
    append(
        &log,
        &[
            click("work.refresh", "mouse"),
            click("work.refresh", "mouse"),
            click("work.refresh", "keyboard"),
            "not json\n".to_owned(),
        ]
        .concat(),
    );
    let mut store = Store::open(&path(dir.path())).unwrap();

    assert_eq!(store.ingest(&Source::Clicks, &log).unwrap(), 3);
    assert!(
        store
            .upkeep(&backup_path(dir.path()), SystemTime::now())
            .unwrap()
    );

    let clicked = |input: &str, count| Clicked {
        id: "work.refresh".to_owned(),
        screen: "work".to_owned(),
        input: input.to_owned(),
        count,
    };
    assert_eq!(
        store.summary().unwrap().clicks,
        [clicked("keyboard", 1), clicked("mouse", 2)]
    );
}

#[test]
fn a_database_from_a_newer_build_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let db = path(dir.path());
    rusqlite::Connection::open(&db)
        .unwrap()
        .pragma_update(None, "user_version", 99)
        .unwrap();

    let refused = Store::open(&db).unwrap_err().to_string();

    assert_eq!(
        refused,
        "analytics database is at version 99, this build knows 6"
    );
}

#[test]
fn upkeep_drops_old_raw_rows_and_keeps_their_totals_in_the_backup() {
    let dir = tempfile::tempdir().unwrap();
    let (log, backup) = (dir.path().join("server.jsonl"), backup_path(dir.path()));
    let mut store = Store::open(&path(dir.path())).unwrap();
    append(&log, &job("a", 1000, "ok"));
    store.ingest(&Source::Jobs, &log).unwrap();
    let now = SystemTime::now();

    assert!(store.upkeep(&backup, now).unwrap());
    assert!(!store.upkeep(&backup, now).unwrap());

    let raw: i64 = rusqlite::Connection::open(path(dir.path()))
        .unwrap()
        .query_row("SELECT count(*) FROM job", [], |row| row.get(0))
        .unwrap();
    assert_eq!(raw, 0);
    assert_eq!(
        Store::open(&backup).unwrap().summary().unwrap().jobs,
        [total("a", 1, 0, 5.0)]
    );
    let mode = fs::metadata(&backup).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(!backup.with_extension("tmp").exists());
}

#[test]
fn each_history_file_is_stored_line_by_line_with_its_own_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&path(dir.path())).unwrap();
    for ws in ["a", "b"] {
        let log = dir.path().join(format!("{ws}.jsonl"));
        append(&log, "{\"kind\":\"hook\",\"at\":1500}\nnot json\n");
        let source = Source::Lines {
            dir: "history",
            ws: ws.to_owned(),
        };

        assert_eq!(store.ingest(&source, &log).unwrap(), 1);
        assert_eq!(store.ingest(&source, &log).unwrap(), 0);
    }

    let stored: Vec<(i64, String, String)> = rusqlite::Connection::open(path(dir.path()))
        .unwrap()
        .prepare("SELECT ts, ws, line FROM record ORDER BY ws")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let line = "{\"kind\":\"hook\",\"at\":1500}";
    assert_eq!(
        stored,
        [
            (1, "a".to_owned(), line.to_owned()),
            (1, "b".to_owned(), line.to_owned())
        ]
    );
}
