//! How many workspaces are active against how many this machine runs well.
//!
//! `overbridge history --by capacity` writes `<meta>/capacity.json`; starting a workspace reads it here.

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value};

/// The limit while nothing is measured.
const COLD_START: u64 = 8;
/// A workspace is active while it ran a check, or was created, this recently.
const RECENT_MS: u64 = 30 * 60_000;
/// How much of a history file's end is searched for a recent check.
const TAIL_BYTES: u64 = 256 * 1024;

/// The root `max-workspaces` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Setting {
    /// Learned from the check history.
    #[default]
    Dynamic,
    Off,
    Fixed(u64),
}

impl Setting {
    /// From the root config's JSON.
    #[must_use]
    pub fn of(root: &Value) -> Self {
        match root.get("maxWorkspaces") {
            Some(Value::String(word)) if word == "off" => Self::Off,
            Some(value) => value.as_u64().map_or(Self::Dynamic, Self::Fixed),
            None => Self::Dynamic,
        }
    }
}

/// Above `ideal` a start warns and an armada holds; above `max` an agent's start asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limit {
    pub ideal: u64,
    pub max: u64,
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn limit_of(repo: &Value) -> Option<Limit> {
    Some(Limit {
        ideal: repo.get("ideal")?.as_u64()?,
        max: repo.get("max")?.as_u64()?,
    })
}

/// The limit for starting work in `repos`: the tightest of them. With no repo named, the best measured one speaks for the
/// machine. `None` when the limit is off.
#[must_use]
pub fn limit(meta: &Path, setting: Setting, repos: &[&str]) -> Option<Limit> {
    let cold = Limit {
        ideal: COLD_START,
        max: COLD_START,
    };

    match setting {
        Setting::Off => None,
        Setting::Fixed(count) => Some(Limit {
            ideal: count,
            max: count,
        }),
        Setting::Dynamic => {
            let snapshot = read_json(&meta.join("capacity.json"));
            let measured = snapshot
                .as_ref()
                .and_then(|report| report.get("repos"))
                .and_then(Value::as_object);
            let found = |repo: &str| measured.and_then(|all| all.get(repo)).and_then(limit_of);
            let tightest = repos
                .iter()
                .map(|repo| found(repo).unwrap_or(cold))
                .min_by_key(|limit| (limit.max, limit.ideal));
            let machine = || {
                measured?
                    .values()
                    .max_by_key(|repo| repo.get("windows").and_then(Value::as_u64))
                    .and_then(limit_of)
            };

            Some(tightest.or_else(machine).unwrap_or(cold))
        }
    }
}

fn set(record: &Map<String, Value>, key: &str) -> bool {
    record.get(key).is_some_and(|value| !value.is_null())
}

fn epoch_ms(time: std::io::Result<std::time::SystemTime>) -> Option<u64> {
    let since = time.ok()?.duration_since(UNIX_EPOCH).ok()?;

    u64::try_from(since.as_millis()).ok()
}

fn is_recent_check(line: &[u8], cutoff: u64) -> bool {
    serde_json::from_slice::<Value>(line).is_ok_and(|record| {
        record.get("kind").and_then(Value::as_str) == Some("check")
            && record
                .get("at")
                .and_then(Value::as_u64)
                .is_some_and(|at| at >= cutoff)
    })
}

/// Whether the history file of a workspace holds a check at or after `cutoff`.
fn checked_since(history: &Path, cutoff: u64) -> bool {
    let Ok(mut file) = File::open(history) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };

    if epoch_ms(meta.modified()).is_some_and(|at| at < cutoff) {
        return false;
    }
    let mut tail = Vec::new();
    let from = meta.len().saturating_sub(TAIL_BYTES);

    if file.seek(SeekFrom::Start(from)).is_err()
        || file.take(u64::MAX).read_to_end(&mut tail).is_err()
    {
        return false;
    }

    tail.split(|byte| *byte == b'\n')
        .any(|line| is_recent_check(line, cutoff))
}

/// The workspaces with a check waiting or running.
fn queued(meta: &Path) -> HashSet<String> {
    fs::read_dir(meta.join("check-queue"))
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter_map(|entry| {
            read_json(&entry.path())?
                .get("ws")?
                .as_str()
                .map(str::to_owned)
        })
        .collect()
}

/// The session ended.
fn exited(meta: &Path, ws: &str) -> bool {
    read_json(&meta.join("agent").join(format!("{ws}.json")))
        .is_some_and(|record| record.get("state").and_then(Value::as_str) == Some("end"))
}

fn modified(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .and_then(|file| epoch_ms(file.modified()))
}

fn thaw_mark(meta: &Path, ws: &str) -> PathBuf {
    meta.join("thawed").join(ws)
}

/// Records that `ws` was brought back, so it counts before it runs a check.
///
/// # Errors
/// The mark cannot be written.
pub fn mark_thawed(meta: &Path, ws: &str) -> std::io::Result<()> {
    fs::create_dir_all(meta.join("thawed"))?;
    fs::write(thaw_mark(meta, ws), [])
}

/// Thawed since `cutoff`, with no session ended after that.
fn revived(meta: &Path, ws: &str, cutoff: u64) -> bool {
    modified(&thaw_mark(meta, ws)).is_some_and(|thawed| {
        let ended = exited(meta, ws)
            && modified(&meta.join("agent").join(format!("{ws}.json")))
                .is_some_and(|ended| ended > thawed);

        thawed >= cutoff && !ended
    })
}

/// The workspaces doing work now: not exited, iceboxed, being removed, admin or review, and with a check queued or
/// run, or created or thawed, in the last 30 minutes.
#[must_use]
pub fn active(root: &Path, meta: &Path, now_ms: u64) -> BTreeSet<String> {
    let cutoff = now_ms.saturating_sub(RECENT_MS);
    let state = read_json(&meta.join("state.json"));
    let queued = queued(meta);

    state
        .as_ref()
        .and_then(|state| state.get("workspaces"))
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .filter(|(ws, record)| {
            let skipped = record.as_object().is_none_or(|record| {
                ["admin", "review", "iceboxed", "removing"]
                    .iter()
                    .any(|key| set(record, key))
            });
            let created = || {
                fs::metadata(root.join(ws))
                    .ok()
                    .and_then(|folder| epoch_ms(folder.created()))
                    .is_some_and(|at| at >= cutoff)
            };

            let working = || {
                !exited(meta, ws)
                    && (queued.contains(*ws)
                        || checked_since(&meta.join("history").join(format!("{ws}.jsonl")), cutoff)
                        || created())
            };

            !skipped && (revived(meta, ws, cutoff) || working())
        })
        .map(|(ws, _)| ws.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, UNIX_EPOCH};

    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::{Limit, Setting, active, limit, mark_thawed};

    fn put(root: &Path, file: &str, text: &str) {
        let path = root.join(file);

        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, text).expect("write");
    }

    #[test]
    fn only_working_workspaces_are_active() {
        let dir = tempfile::tempdir().expect("tmp");
        let meta = dir.path().join(".overbridge");
        // far past the folders' creation, so only checks and tickets make a workspace recent
        let now = 4_000_000_000_000_u64;
        let check = |at: u64| format!("{{\"kind\":\"check\",\"at\":{at}}}\n");

        put(
            &meta,
            "state.json",
            &json!({ "workspaces": {
                "ran": {}, "queued": {}, "quiet": {}, "gone": {}, "iced": { "iceboxed": true },
                "admin": { "admin": true }, "review": { "review": {} },
                "thawed": {}, "left": {},
            }})
            .to_string(),
        );
        for ws in ["ran", "gone", "iced", "admin", "review"] {
            put(&meta, &format!("history/{ws}.jsonl"), &check(now - 1_000));
        }
        put(&meta, "history/quiet.jsonl", &check(now - 3_600_000));
        // written "now" by the injected clock, so the age of a file never hides its records
        for ws in ["ran", "quiet", "gone", "iced", "admin", "review"] {
            let file = fs::File::options()
                .write(true)
                .open(meta.join(format!("history/{ws}.jsonl")))
                .expect("open");

            file.set_modified(UNIX_EPOCH + Duration::from_millis(now))
                .expect("mtime");
        }
        put(&meta, "check-queue/a.json", r#"{"pid":1,"ws":"queued"}"#);
        put(&meta, "agent/gone.json", r#"{"state":"end"}"#);
        // one session ended before its thaw, the other after it
        for ws in ["thawed", "left"] {
            mark_thawed(&meta, ws).expect("mark");
            put(&meta, &format!("agent/{ws}.json"), r#"{"state":"end"}"#);
        }
        for (path, at) in [
            ("thawed/thawed", now - 1_000),
            ("agent/thawed.json", now - 2_000),
            ("thawed/left", now - 2_000),
            ("agent/left.json", now - 1_000),
        ] {
            let file = fs::File::options()
                .write(true)
                .open(meta.join(path))
                .expect("open");

            file.set_modified(UNIX_EPOCH + Duration::from_millis(at))
                .expect("mtime");
        }

        assert_eq!(
            active(dir.path(), &meta, now)
                .into_iter()
                .collect::<Vec<_>>(),
            ["queued", "ran", "thawed"]
        );
    }

    #[rstest]
    #[case::the_repo(Setting::Dynamic, &["app"], Some((10, 13)))]
    #[case::the_tightest_of_two(Setting::Dynamic, &["app", "lib"], Some((4, 6)))]
    #[case::an_unmeasured_repo(Setting::Dynamic, &["new"], Some((8, 8)))]
    #[case::no_repo_takes_the_best_measured(Setting::Dynamic, &[], Some((10, 13)))]
    #[case::a_fixed_number(Setting::Fixed(3), &["app"], Some((3, 3)))]
    #[case::off(Setting::Off, &["app"], None)]
    fn the_limit_comes_from_the_setting_and_the_snapshot(
        #[case] setting: Setting,
        #[case] repos: &[&str],
        #[case] want: Option<(u64, u64)>,
    ) {
        let dir = tempfile::tempdir().expect("tmp");

        put(
            dir.path(),
            "capacity.json",
            &json!({ "repos": {
                "app": { "ideal": 10, "max": 13, "windows": 200 },
                "lib": { "ideal": 4, "max": 6, "windows": 9 },
            }})
            .to_string(),
        );

        assert_eq!(
            limit(dir.path(), setting, repos),
            want.map(|(ideal, max)| Limit { ideal, max })
        );
    }
}
