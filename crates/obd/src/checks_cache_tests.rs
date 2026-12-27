use std::io::Write as _;

use ob_checks::Disk;
use pretty_assertions::assert_eq;

use super::*;

const HOUR: i64 = 3_600_000;
const NOW: i64 = 1_800_000_000_000;

fn append(meta: &Path, id: &str, at: i64) {
    append_to(meta, "ws1", id, at);
}

fn append_to(meta: &Path, ws: &str, id: &str, at: i64) {
    let dir = meta.join("history");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(format!("{ws}.jsonl")))
        .unwrap();
    for (event, at) in [("PreToolUse", at), ("PostToolUse", at.saturating_add(1))] {
        writeln!(
            file,
            r#"{{"kind":"claude","at":{at},"event":"{event}","tool":"Bash","id":"{id}"}}"#
        )
        .unwrap();
    }
}

fn disk(meta: &Path) -> Disk {
    Disk::new(meta.to_path_buf(), Box::new(|_| false))
}

fn starts(meta: &Path, cache: &ChecksCache, logs: Option<AnalyticsHandle>, now: i64) -> Vec<f64> {
    Cached::new(disk(meta), cache, meta, Windowed::new(meta, logs))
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

/// The files, noting each workspace read whole.
struct Noted {
    files: Windowed,
    read: Vec<String>,
}

impl Noted {
    fn new(meta: &Path) -> Self {
        Self {
            files: Windowed::new(meta, None),
            read: Vec::new(),
        }
    }
}

impl Whole for Noted {
    fn whole(&mut self, ws: &str, since_ms: i64) -> (Vec<u8>, Resume) {
        self.read.push(ws.to_owned());
        self.files.whole(ws, since_ms)
    }
}

/// The workspaces read whole, and the id of each Bash call listed.
fn noted(meta: &Path, cache: &ChecksCache) -> (Vec<String>, Vec<String>) {
    let mut source = Cached::new(disk(meta), cache, meta, Noted::new(meta));
    let listed = source
        .calls(Tool::Bash, NOW.saturating_sub(HOUR), NOW)
        .into_iter()
        .map(|call| call.id)
        .collect();

    (source.history.read, listed)
}

fn write_line(meta: &Path, line: &str) {
    let dir = meta.join("history");
    std::fs::create_dir_all(&dir).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ws1.jsonl"))
        .unwrap();
    writeln!(file, "{line}").unwrap();
}

fn event(meta: &Path, event: &str, id: &str, at: i64) {
    write_line(
        meta,
        &format!(r#"{{"kind":"claude","at":{at},"event":"{event}","tool":"Bash","id":"{id}"}}"#),
    );
}

#[test]
fn an_append_is_folded_without_reading_the_log_again() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append_to(meta, "ws1", "a", NOW.saturating_sub(3_000));
    append_to(meta, "ws2", "b", NOW.saturating_sub(2_000));
    noted(meta, &cache);

    append_to(meta, "ws1", "c", NOW.saturating_sub(1_000));

    assert_eq!(
        noted(meta, &cache),
        (Vec::new(), ["c", "b", "a"].map(str::to_owned).to_vec())
    );
}

#[test]
fn a_trimmed_log_is_read_whole_again() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append(meta, "a", NOW.saturating_sub(3_000));
    noted(meta, &cache);

    std::fs::remove_file(meta.join("history/ws1.jsonl")).unwrap();
    append(meta, "b", NOW.saturating_sub(2_000));
    append(meta, "c", NOW.saturating_sub(1_000));

    assert_eq!(
        noted(meta, &cache),
        (
            vec!["ws1".to_owned()],
            ["c", "b"].map(str::to_owned).to_vec()
        )
    );
}

#[test]
fn a_call_open_at_the_last_read_is_closed_by_an_appended_line() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    let start = NOW.saturating_sub(3_000);
    event(meta, "PreToolUse", "a", start);
    let ends = || {
        Cached::new(disk(meta), &cache, meta, Windowed::new(meta, None))
            .calls(Tool::Bash, NOW.saturating_sub(HOUR), NOW)
            .iter()
            .map(|call| call.end)
            .collect::<Vec<_>>()
    };
    assert_eq!(ends(), [None]);

    event(meta, "PostToolUse", "a", start.saturating_add(1_000));

    assert_eq!(ends(), [Some(1_799_999_998_000.0)]);
}

#[test]
fn an_appended_context_reaches_the_run_inside_an_earlier_read_call() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    let start = NOW.saturating_sub(3_000);
    event(meta, "PreToolUse", "a", start);
    write_line(
        meta,
        &format!(
            r#"{{"kind":"check","at":{},"repo":"r","command":"c","cls":"test","queuedMs":0,"runMs":1,"exit":0}}"#,
            start.saturating_add(500)
        ),
    );
    let added = || {
        Cached::new(disk(meta), &cache, meta, Windowed::new(meta, None))
            .checks(NOW.saturating_sub(HOUR), NOW)
            .iter()
            .map(|run| run.ctx.as_ref().and_then(|ctx| ctx.added))
            .collect::<Vec<_>>()
    };
    assert_eq!(added(), [None]);

    event(meta, "PostToolUse", "a", start.saturating_add(1_000));
    added();
    write_line(
        meta,
        &format!(
            r#"{{"kind":"context","at":{},"calls":[{{"id":"a","added":7}}]}}"#,
            start.saturating_add(1_100)
        ),
    );

    assert_eq!(added(), [Some(7)]);
}

/// The files, with a line landing in `ws2` while `ws1` is read.
struct Racing(Noted);

impl Whole for Racing {
    fn whole(&mut self, ws: &str, since_ms: i64) -> (Vec<u8>, Resume) {
        if ws == "ws1" {
            append_to(&self.0.files.meta, "ws2", "late", NOW.saturating_sub(1_000));
            std::fs::write(self.0.files.meta.join("history/ws1.jsonl"), "").unwrap();
        }
        self.0.whole(ws, since_ms)
    }
}

#[test]
fn a_line_written_during_another_workspaces_read_is_read_next_time() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append_to(meta, "ws1", "a", NOW.saturating_sub(3_000));
    append_to(meta, "ws2", "b", NOW.saturating_sub(2_000));
    Cached::new(disk(meta), &cache, meta, Racing(Noted::new(meta))).calls(
        Tool::Bash,
        NOW.saturating_sub(HOUR),
        NOW,
    );

    let (_, listed) = noted(meta, &cache);

    assert!(listed.contains(&"late".to_owned()));
}

#[test]
fn a_run_appended_after_its_call_closed_takes_that_calls_context() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    let start = NOW.saturating_sub(3_000);
    event(meta, "PreToolUse", "a", start);
    event(meta, "PostToolUse", "a", start.saturating_add(1_000));
    write_line(
        meta,
        &format!(
            r#"{{"kind":"context","at":{},"calls":[{{"id":"a","added":7}}]}}"#,
            start.saturating_add(1_100)
        ),
    );
    let added = || {
        Cached::new(disk(meta), &cache, meta, Windowed::new(meta, None))
            .checks(NOW.saturating_sub(HOUR), NOW)
            .iter()
            .map(|run| run.ctx.as_ref().and_then(|ctx| ctx.added))
            .collect::<Vec<_>>()
    };
    added();

    write_line(
        meta,
        &format!(
            r#"{{"kind":"check","at":{},"repo":"r","command":"c","cls":"test","queuedMs":0,"runMs":1,"exit":0}}"#,
            start.saturating_add(500)
        ),
    );

    assert_eq!(added(), [Some(7)]);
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
