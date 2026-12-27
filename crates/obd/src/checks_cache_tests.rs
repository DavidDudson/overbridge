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

/// [`Disk`] that notes each workspace it reads.
struct Noted {
    disk: Disk,
    read: Vec<String>,
}

impl Source for Noted {
    fn queue(&mut self, now_ms: i64) -> QueueData {
        self.disk.queue(now_ms)
    }

    fn move_check(&mut self, name: &str, step: Move) -> Result<(), MoveError> {
        self.disk.move_check(name, step)
    }

    fn kill_check(&mut self, name: &str) -> Option<Ticket> {
        self.disk.kill_check(name)
    }

    fn checks(&mut self, since_ms: i64, now_ms: i64) -> Vec<RecentCheck> {
        self.disk.checks(since_ms, now_ms)
    }

    fn calls(&mut self, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        self.disk.calls(tool, since_ms, now_ms)
    }
}

impl PerWorkspace for Noted {
    fn history_workspaces(&self) -> Vec<String> {
        self.disk.history_workspaces()
    }

    fn checks_of(&mut self, ws: &str, since_ms: i64) -> Vec<RecentCheck> {
        self.disk.checks_of(ws, since_ms)
    }

    fn calls_of(&mut self, ws: &str, tool: Tool, since_ms: i64, now_ms: i64) -> Vec<Call> {
        self.read.push(ws.to_owned());
        self.disk.calls_of(ws, tool, since_ms, now_ms)
    }
}

fn noted(meta: &Path, cache: &ChecksCache) -> (Vec<String>, Vec<String>) {
    let inner = Noted {
        disk: Disk::new(meta.to_path_buf(), Box::new(|_| false)),
        read: Vec::new(),
    };
    let mut source = Cached::new(inner, cache, meta);
    let listed = source
        .calls(Tool::Bash, NOW.saturating_sub(HOUR), NOW)
        .into_iter()
        .map(|call| call.ws)
        .collect();

    (source.inner.read, listed)
}

#[test]
fn only_a_workspace_whose_log_changed_is_read_again() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append_to(meta, "ws1", "a", NOW.saturating_sub(3_000));
    append_to(meta, "ws2", "b", NOW.saturating_sub(2_000));
    noted(meta, &cache);

    append_to(meta, "ws1", "c", NOW.saturating_sub(1_000));
    let (read, listed) = noted(meta, &cache);

    assert_eq!(
        (read, listed),
        (
            vec!["ws1".to_owned()],
            ["ws1", "ws2", "ws1"].map(str::to_owned).to_vec()
        )
    );
}

#[test]
fn a_line_written_during_another_workspaces_read_is_read_next_time() {
    let root = tempfile::tempdir().unwrap();
    let meta = root.path();
    let cache = ChecksCache::default();
    append_to(meta, "ws1", "a", NOW);
    append_to(meta, "ws2", "b", NOW);
    let read = |appending: bool| {
        let mut read = Vec::new();
        cache.rows(
            (Shown::Bash, HOUR),
            meta,
            ["ws1", "ws2"].map(str::to_owned).to_vec(),
            |ws| {
                if appending && ws == "ws1" {
                    append_to(meta, "ws2", "c", NOW);
                }
                read.push(ws.to_owned());
                Rows::Calls(Vec::new().into())
            },
        );
        read
    };
    read(true);

    assert_eq!(read(false), ["ws2"]);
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
