use std::io::Write as _;

use ob_checks::Disk;
use pretty_assertions::assert_eq;

use super::*;

const HOUR: i64 = 3_600_000;
const NOW: i64 = 1_800_000_000_000;

fn append(meta: &Path, id: &str, at: i64) {
    let dir = meta.join("history");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ws1.jsonl"))
        .unwrap();
    for (event, at) in [("PreToolUse", at), ("PostToolUse", at.saturating_add(1))] {
        writeln!(
            file,
            r#"{{"kind":"claude","at":{at},"event":"{event}","tool":"Bash","id":"{id}"}}"#
        )
        .unwrap();
    }
}

fn starts(meta: &Path, cache: &ChecksCache, logs: Option<AnalyticsHandle>, now: i64) -> Vec<f64> {
    let disk = Disk::new(meta.to_path_buf(), Box::new(|_| false));
    let disk = match logs {
        Some(analytics) => disk.reading(Box::new(Windowed::new(analytics))),
        None => disk,
    };

    Cached::new(disk, cache, meta)
        .calls(Tool::Bash, now.saturating_sub(HOUR), now)
        .iter()
        .map(|call| call.start)
        .collect()
}

#[test]
fn held_rows_are_kept_until_history_changes_and_leave_the_window_with_time() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append(meta, "old", NOW.saturating_sub(HOUR).saturating_add(60_000));
    append(meta, "new", NOW.saturating_sub(60_000));
    let both = [1_799_999_940_000.0, 1_799_996_460_000.0];
    assert_eq!(starts(meta, &cache, None, NOW), both);

    assert_eq!(
        starts(meta, &cache, None, NOW.saturating_add(120_000)),
        both[..1]
    );

    append(meta, "newest", NOW);
    assert_eq!(
        starts(meta, &cache, None, NOW.saturating_add(120_000)),
        [1_800_000_000_000.0, 1_799_999_940_000.0]
    );
}

#[test]
fn the_database_serves_the_window() {
    let root = tempfile::tempdir().unwrap();
    let analytics = AnalyticsHandle::new(root.path());
    let meta = analytics.meta().to_path_buf();
    append(&meta, "before", NOW.saturating_sub(HOUR.saturating_mul(2)));
    append(&meta, "within", NOW.saturating_sub(60_000));

    let found = starts(&meta, &ChecksCache::default(), Some(analytics), NOW);

    assert_eq!(found, [1_799_999_940_000.0]);
    assert!(ob_analytics::path(&meta).exists());
}
