//! Reading the workspace inbox, `<meta>/inbox/<ws>.json`, under the `mkdir` lock its writers take.

use std::fs::{self, DirBuilder};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use crate::{LockError, Pace, write_atomic_mode};

const LOCK_WAIT: Duration = Duration::from_secs(2);
const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_POLL: Duration = Duration::from_millis(10);

/// The inbox file of `ws`.
#[must_use]
pub fn path(meta: &Path, ws: &str) -> PathBuf {
    meta.join("inbox").join(format!("{ws}.json"))
}

fn is_unread(event: &Value) -> bool {
    event.get("readAtMs").and_then(Value::as_u64).is_none()
}

fn events(file: &Path) -> Vec<Value> {
    fs::read_to_string(file)
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|mut root| root.get_mut("events")?.as_array_mut().map(std::mem::take))
        .unwrap_or_default()
}

fn text_of<'event>(event: &'event Value, key: &str) -> &'event str {
    event.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn render(event: &Value) -> String {
    let mut out = format!(
        "[{}] {}",
        text_of(event, "category"),
        text_of(event, "summary")
    );
    let body = text_of(event, "body").trim_end();
    let report = text_of(event, "reportPath");

    // before the body, so a cut never loses where the rest is
    if !report.is_empty() {
        out.push_str("\nfull output: ");
        out.push_str(report);
    }
    if !body.trim().is_empty() {
        out.push('\n');
        out.push_str(body);
    }

    out
}

/// `text` cut to at most `limit` characters, saying so.
fn cut(text: String, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text;
    }
    let kept: String = text.chars().take(limit).collect();

    format!("{kept}\n(cut)")
}

/// The unread events that fit in `limit` characters, most urgent then oldest first, marked read. At least one is taken,
/// cut to the limit; the rest stay unread.
fn take(events: &mut [Value], limit: usize, now_ms: u64) -> Vec<String> {
    let mut order: Vec<&mut Value> = events.iter_mut().filter(|event| is_unread(event)).collect();

    order.sort_by_key(|event| {
        let number = |key: &str| event.get(key).and_then(Value::as_u64).unwrap_or(u64::MAX);

        (number("priority"), number("atMs"))
    });
    let mut taken = Vec::new();
    let mut used = 0_usize;

    for event in order {
        let text = cut(render(event), limit);
        // the blank line that joins it to the one before
        used = used.saturating_add(text.chars().count().saturating_add(if taken.is_empty() {
            0
        } else {
            2
        }));

        if !taken.is_empty() && used > limit {
            break;
        }
        if let Some(fields) = event.as_object_mut() {
            fields.insert("readAtMs".to_owned(), json!(now_ms));
            taken.push(text);
        }
    }

    taken
}

/// Whether an event of `ws` waits to be read.
#[must_use]
pub fn has_unread(meta: &Path, ws: &str) -> bool {
    events(&path(meta, ws)).iter().any(is_unread)
}

/// Take the unread events of `ws` as text, marking them read; none when there are none or the lock stayed held.
///
/// # Errors
/// The lock folder cannot be made or the file cannot be written; nothing is taken then.
pub fn take_unread(
    meta: &Path,
    ws: &str,
    limit: usize,
    pace: &impl Pace,
    now_ms: u64,
) -> Result<Option<String>, LockError> {
    let file = path(meta, ws);

    // the common case: nothing unread, so take no lock
    if !events(&file).iter().any(is_unread) {
        return Ok(None);
    }
    let lock = PathBuf::from(format!("{}.lock", file.display()));
    let started = pace.now();
    let deadline = started.checked_add(LOCK_WAIT).unwrap_or(started);

    while DirBuilder::new().create(&lock).is_err() {
        let stale = fs::metadata(&lock)
            .and_then(|found| found.modified())
            .ok()
            .and_then(|modified| SystemTime::now().duration_since(modified).ok())
            .is_some_and(|age| age > LOCK_STALE);

        if stale {
            drop(fs::remove_dir(&lock));
        }
        if pace.now() >= deadline {
            return Ok(None);
        }
        pace.pause(LOCK_POLL);
    }
    let mut held = events(&file);
    let taken = take(&mut held, limit, now_ms);
    let text = format!("{}\n", json!({ "events": held }));
    let written = write_atomic_mode(&file, text.as_bytes(), 0o600);

    drop(fs::remove_dir(&lock));

    Ok((written.is_ok() && !taken.is_empty()).then(|| taken.join("\n\n")))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::SystemPace;

    fn seed(meta: &Path, events: &Value) {
        fs::create_dir_all(meta.join("inbox")).unwrap();
        fs::write(path(meta, "w1"), json!({ "events": events }).to_string()).unwrap();
    }

    fn event(id: &str, priority: u64, summary: &str) -> Value {
        json!({"id": id, "category": "info", "priority": priority, "atMs": 1, "summary": summary, "body": ""})
    }

    #[test]
    fn takes_unread_events_once_most_urgent_first() {
        let meta = tempfile::tempdir().unwrap();
        seed(
            meta.path(),
            &json!([event("a", 6, "later"), event("b", 0, "first")]),
        );

        let take = || take_unread(meta.path(), "w1", 1000, &SystemPace, 9).unwrap();

        assert_eq!(take().as_deref(), Some("[info] first\n\n[info] later"));
        assert_eq!(take(), None);
    }

    #[test]
    fn a_cut_event_keeps_its_report_path() {
        let meta = tempfile::tempdir().unwrap();
        let mut long = event("a", 3, "failed");
        long["body"] = json!("x".repeat(100));
        long["reportPath"] = json!("/r/1.log");
        seed(meta.path(), &json!([long]));

        let got = take_unread(meta.path(), "w1", 40, &SystemPace, 9)
            .unwrap()
            .unwrap();

        assert!(got.starts_with("[info] failed\nfull output: /r/1.log\n"));
    }

    #[test]
    fn leaves_what_does_not_fit_unread() {
        let meta = tempfile::tempdir().unwrap();
        seed(
            meta.path(),
            &json!([event("a", 1, "one"), event("b", 2, "two")]),
        );

        let take = || take_unread(meta.path(), "w1", 12, &SystemPace, 9).unwrap();

        assert_eq!(take().as_deref(), Some("[info] one"));
        assert_eq!(take().as_deref(), Some("[info] two"));
    }
}
