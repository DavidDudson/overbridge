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
fn perf_json_counts_the_tasks_of_the_state_file_without_their_titles() {
    let root = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(
        meta.join("state.json"),
        r#"{"version":1,"workspaces":{"a":{"repos":{},"tasks":[{"title":"secret title"}]},"b":{"repos":{}}}}"#,
    )
    .unwrap_or_else(|err| panic!("{err}"));

    ob_history_native::refresh_perf(&meta, rows_as_left).unwrap_or_else(|err| panic!("{err}"));

    let text =
        std::fs::read_to_string(meta.join("perf.json")).unwrap_or_else(|err| panic!("{err}"));
    let views: Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(
        views["windows"]["all"]["tasks"],
        json!([{"ws": "a", "left": 1, "blocked": 0, "acsMet": 0, "acsSkipped": 0, "acsOpen": 0, "removed": false}])
    );
    assert!(!text.contains("secret title"));
}
