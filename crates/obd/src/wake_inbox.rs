//! The workspace inbox file the wake tick writes: `<meta>/inbox/<ws>.json` under the `mkdir` lock that `ob-work`'s `inbox`
//! command also takes. Keep the event shape in step with `ob-work/src/inbox.rs`.

use std::fs::{self, DirBuilder};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use serde_json::{Value, json};

/// The inbox priority of a check result.
const CHECK_RESULT_PRIORITY: u8 = 3;
const CATEGORIES: [(&str, u8); 6] = [
    ("conflict", 0),
    ("ci-failure", 1),
    ("review-feedback", 2),
    ("check-result", CHECK_RESULT_PRIORITY),
    ("next-stack", 5),
    ("info", 6),
];
const LOCK_WAIT: Duration = Duration::from_millis(2_000);
const LOCK_STALE: Duration = Duration::from_millis(10_000);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// One inbox event, in the key order the inbox file keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Event {
    pub id: String,
    pub category: String,
    pub priority: u8,
    pub at_ms: u64,
    pub summary: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub report_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub read_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempts: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gave_up_at_ms: Option<u64>,
}

impl Event {
    /// A check result event.
    pub(crate) fn check_result(
        id: String,
        at_ms: u64,
        summary: String,
        body: String,
        report_path: Option<String>,
    ) -> Self {
        Self {
            id,
            category: "check-result".to_owned(),
            priority: CHECK_RESULT_PRIORITY,
            at_ms,
            summary,
            body,
            report_path,
            read_at_ms: None,
            attempts: None,
            retry_at_ms: None,
            gave_up_at_ms: None,
        }
    }
}

/// The event in `value`: none when a required field is missing or of the wrong type.
fn parse_event(value: &Value) -> Option<Event> {
    let text = |key: &str| value.get(key)?.as_str().map(str::to_owned);
    let number = |key: &str| value.get(key)?.as_u64();
    let category = text("category")?;
    let priority = CATEGORIES
        .iter()
        .find_map(|(name, rank)| (*name == category).then_some(*rank))?;

    Some(Event {
        id: text("id")?,
        priority,
        category,
        at_ms: number("atMs")?,
        summary: text("summary")?,
        body: text("body").unwrap_or_default(),
        report_path: text("reportPath"),
        read_at_ms: number("readAtMs"),
        attempts: number("attempts"),
        retry_at_ms: number("retryAtMs"),
        gave_up_at_ms: number("gaveUpAtMs"),
    })
}

fn file_of(meta: &Path, ws: &str) -> PathBuf {
    meta.join("inbox").join(format!("{ws}.json"))
}

/// The events in the workspace's inbox file.
pub(crate) fn read(meta: &Path, ws: &str) -> Vec<Event> {
    fs::read_to_string(file_of(meta, ws))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|root| {
            root.get("events")?
                .as_array()
                .map(|events| events.iter().filter_map(parse_event).collect())
        })
        .unwrap_or_default()
}

fn try_lock(lock: &Path) -> bool {
    if DirBuilder::new().create(lock).is_ok() {
        return true;
    }
    let stale = fs::metadata(lock)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
        .is_some_and(|age| age > LOCK_STALE);

    if stale {
        drop(fs::remove_dir(lock));
    }

    false
}

/// Applies `change` under the workspace's lock; false when the lock was not got in time or the file was not written.
pub(crate) fn update(
    meta: &Path,
    ws: &str,
    change: &mut dyn FnMut(Vec<Event>) -> Vec<Event>,
) -> bool {
    let file = file_of(meta, ws);
    let Some(dir) = file.parent() else {
        return false;
    };
    let lock = PathBuf::from(format!("{}.lock", file.display()));

    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let started = Instant::now();
    let until = started.checked_add(LOCK_WAIT).unwrap_or(started);

    while !try_lock(&lock) {
        if Instant::now() >= until {
            return false;
        }
        ob_fs::Pace::pause(&ob_fs::SystemPace, LOCK_POLL);
    }
    let next = change(read(meta, ws));

    let written = if next.is_empty() {
        fs::remove_file(&file).is_ok() || !file.exists()
    } else {
        let text = format!("{}\n", json!({ "events": next }));

        ob_fs::write_atomic_mode(&file, text.as_bytes(), 0o600).is_ok()
    };
    drop(fs::remove_dir(&lock));

    written
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn an_event_round_trips_in_the_typescript_key_order() {
        let dir = tempfile::tempdir().expect("tmp");
        let mut event = Event::check_result(
            "check-result:b:x".into(),
            5,
            "sum".into(),
            "body".into(),
            Some("/r.txt".into()),
        );
        event.attempts = Some(1);
        let stored = update(dir.path(), "w", &mut |all| {
            let mut next = all;
            next.push(event.clone());
            next
        });
        let text = fs::read_to_string(file_of(dir.path(), "w")).expect("file");

        assert!(stored);
        assert_eq!(
            text,
            "{\"events\":[{\"id\":\"check-result:b:x\",\"category\":\"check-result\",\"priority\":3,\"atMs\":5,\"summary\":\"sum\",\"body\":\"body\",\"reportPath\":\"/r.txt\",\"attempts\":1}]}\n"
        );
        assert_eq!(read(dir.path(), "w"), vec![event]);
    }

    #[test]
    fn an_emptied_inbox_removes_its_file() {
        let dir = tempfile::tempdir().expect("tmp");

        assert!(update(dir.path(), "w", &mut |_| vec![Event::check_result(
            "i".into(),
            1,
            "s".into(),
            String::new(),
            None
        )]));
        assert!(update(dir.path(), "w", &mut |_| Vec::new()));
        assert!(!file_of(dir.path(), "w").exists());
    }
}
