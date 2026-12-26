//! `refresh_perf` puts each workspace of `state.json` into `perf.json` with the counts the caller's counter made.

use ob_proto::gui::TaskCounts;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn rows_as_left(rows: &[Value]) -> Option<TaskCounts> {
    (!rows.is_empty()).then(|| TaskCounts {
        left: rows.len().try_into().unwrap_or_default(),
        ..TaskCounts::default()
    })
}

#[test]
fn the_perf_views_count_the_tasks_of_the_state_file_without_their_titles() {
    let root = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(
        meta.join("state.json"),
        r#"{"version":1,"workspaces":{"a":{"repos":{},"tasks":[{"title":"secret title"}]},"b":{"repos":{}}}}"#,
    )
    .unwrap_or_else(|err| panic!("{err}"));

    let text = ob_history_native::fold_perf(&meta, rows_as_left, &|_| None)
        .unwrap_or_else(|err| panic!("{err}"));
    let views: Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        views["windows"]["all"]["tasks"],
        json!([{"ws": "a", "left": 1, "blocked": 0, "acsMet": 0, "acsSkipped": 0, "acsOpen": 0, "removed": false}])
    );
    assert!(!text.contains("secret title"));
}

#[test]
fn the_perf_views_are_stamped_when_the_fold_ends() {
    let root = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
    let ticks = std::cell::Cell::new(0.0);
    let clock = || {
        ticks.set(ticks.get() + 1000.0);
        ticks.get()
    };

    let text = ob_history_native::fold_perf_clocked(
        &meta,
        &ob_history::store::Files(&meta),
        rows_as_left,
        &|_| None,
        &clock,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let views: Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(views["at"], json!(2000));
}
