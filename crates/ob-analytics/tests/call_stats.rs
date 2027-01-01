use std::fs;

use ob_analytics::{CallStat, Source, Store, path};
use pretty_assertions::assert_eq;

fn call(at: u64, ms: u64, outcome: &str) -> String {
    format!(
        "{{\"kind\":\"call\",\"at\":{at},\"ms\":{ms},\"surface\":\"cli\",\"caller\":\"agent\",\"cmd\":[\"pr\"],\"flags\":[],\"argc\":1,\"outcome\":\"{outcome}\"}}\n"
    )
}

#[test]
fn a_window_has_percentiles_and_all_of_history_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("calls.jsonl");
    let lines = [
        call(1_000_000, 100, "ok"),
        call(2_000_000, 10, "ok"),
        call(2_001_000, 30, "error"),
    ];
    fs::write(&log, lines.concat()).unwrap();
    let mut store = Store::open(&path(dir.path())).unwrap();
    store.ingest(&Source::Calls, &log).unwrap();
    let stat = |count, ms, max_ms, p50_ms, p95_ms| CallStat {
        name: "pr".to_owned(),
        count,
        errors: 1,
        ms,
        max_ms,
        p50_ms,
        p95_ms,
    };

    assert_eq!(
        store.call_stats(Some(1500)).unwrap(),
        [stat(2, 40.0, 30.0, Some(10.0), Some(30.0))]
    );
    assert_eq!(
        store.call_stats(None).unwrap(),
        [stat(3, 140.0, 100.0, None, None)]
    );
}
