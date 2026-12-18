//! The webhook hints (port of `src/watch-hints.ts`): `<meta>/watch-hints.jsonl`, appended by the receiver and taken whole by the
//! next PR list refresh.

use std::io::Write as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// A hint older than this is dropped: the reconcile poll has long since covered it.
pub const HINT_MAX_AGE_MS: u64 = 15 * 60_000;

/// `<meta>/watch-hints.jsonl`, which `src/watch-hints.ts` takes whole on the next PR list refresh.
#[must_use]
pub fn hints_path(meta: &Path) -> PathBuf {
    meta.join("watch-hints.jsonl")
}

fn taken_path(meta: &Path) -> PathBuf {
    let mut name = hints_path(meta).into_os_string();
    name.push(".taken");
    PathBuf::from(name)
}
fn append(path: &Path, text: &str) -> std::io::Result<()> {
    std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(0o600)
        .open(path)?
        .write_all(text.as_bytes())
}

/// Whether a line of the hints file is a hint young enough to count: an object with a `repo` and an `at`.
fn young_hint(line: &str, now: u64) -> bool {
    let Ok(Value::Object(opts)) = serde_json::from_str::<Value>(line) else {
        return false;
    };
    let repo = opts
        .get("repo")
        .and_then(Value::as_str)
        .is_some_and(|result| !result.is_empty());
    let at = opts.get("at").and_then(Value::as_u64);
    repo && at.is_some_and(|at| now.saturating_sub(at) <= HINT_MAX_AGE_MS)
}

/// Take the hints the webhook receiver appended and count the young ones.
///
/// Those left from an earlier take are included. The live
/// file is renamed first, so a hint appended meanwhile lands in a fresh file and none is lost or read twice; the taken file
/// stays until [`drop_hints`].
#[must_use]
pub fn take_hints(meta: &Path, now: u64) -> usize {
    let live = hints_path(meta);
    let taken = taken_path(meta);
    let fresh = meta.join(format!("watch-hints.jsonl.{}.new", std::process::id()));
    if std::fs::rename(&live, &fresh).is_ok()
        && let Ok(text) = std::fs::read_to_string(&fresh)
    {
        let _kept = append(&taken, &text).is_ok();
    }
    let _gone = std::fs::remove_file(&fresh).is_ok();
    std::fs::read_to_string(&taken).map_or(0, |ticket| {
        ticket.lines().filter(|left| young_hint(left, now)).count()
    })
}

/// Delete the hints [`take_hints`] counted, once the read they asked for is written.
pub fn drop_hints(meta: &Path) {
    let _gone = std::fs::remove_file(taken_path(meta)).is_ok();
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const NOW: u64 = 10_000_000;

    fn meta() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    #[test]
    fn hints_count_until_dropped_and_old_or_malformed_lines_do_not() {
        let msg = meta();
        let young = format!(
            r#"{{"repo":"o/r","at":{},"numbers":[1],"event":"x","delivery":"d"}}"#,
            NOW - 1000
        );
        let old = format!(r#"{{"repo":"o/r","at":{}}}"#, NOW - HINT_MAX_AGE_MS - 1);
        std::fs::write(
            hints_path(msg.path()),
            format!("{young}\n{old}\nnot json\n{{\"repo\":\"\",\"at\":{NOW}}}\n"),
        )
        .unwrap();
        assert_eq!(take_hints(msg.path(), NOW), 1);
        assert!(!hints_path(msg.path()).exists(), "the live file was taken");
        // an earlier take stays until dropped, so a crash before the read is written loses nothing
        assert_eq!(take_hints(msg.path(), NOW), 1);
        drop_hints(msg.path());
        assert_eq!(take_hints(msg.path(), NOW), 0);
    }
}
