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

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
        })
}

/// Logs that hold the fold until the clock has moved, and note when they let it go.
#[derive(Debug, Default)]
struct Held(std::sync::atomic::AtomicU64);

impl ob_history::store::Logs for Held {
    fn workspaces(&self, _dir: &str) -> Vec<String> {
        let asked = now_ms();
        while now_ms() < asked.saturating_add(5) {
            std::hint::spin_loop();
        }
        self.0.store(now_ms(), std::sync::atomic::Ordering::SeqCst);

        Vec::new()
    }

    fn lines(&self, _dir: &str, _ws: &str) -> Vec<u8> {
        Vec::new()
    }
}

#[test]
fn the_perf_views_are_stamped_when_the_fold_ends() {
    let root = tempfile::tempdir().unwrap_or_else(|err| panic!("{err}"));
    let meta = root.path().join(".overbridge");
    std::fs::create_dir_all(&meta).unwrap_or_else(|err| panic!("{err}"));
    let logs = Held::default();

    let text = ob_history_native::fold_perf_from(&meta, &logs, rows_as_left, &|_| None)
        .unwrap_or_else(|err| panic!("{err}"));
    let views: Value = serde_json::from_str(&text).unwrap_or_else(|err| panic!("{err}"));

    assert!(views["at"].as_u64() >= Some(logs.0.load(std::sync::atomic::Ordering::SeqCst)));
}
