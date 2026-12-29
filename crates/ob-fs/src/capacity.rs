//! How many workspaces are active against how many this machine runs well.
//!
//! `overbridge history --by capacity` writes `<meta>/capacity.json`; starting a workspace reads it here.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value};

use crate::liveness::{agent_detail, agent_state_path};

/// The limit while nothing is measured.
const COLD_START: u64 = 8;
/// How long a workspace just created or thawed counts while its agent has not begun a turn.
const STARTING_MS: u64 = 5 * 60_000;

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

/// The agent's last recorded word, however old.
fn recorded(meta: &Path, ws: &str) -> Option<String> {
    read_json(&agent_state_path(meta, ws))?
        .get("state")?
        .as_str()
        .map(str::to_owned)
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

/// Created or thawed since `cutoff`, with its agent not yet past the start.
fn starting(root: &Path, meta: &Path, ws: &str, cutoff: u64) -> bool {
    let created = fs::metadata(root.join(ws))
        .ok()
        .and_then(|folder| epoch_ms(folder.created()));
    let began = created
        .max(modified(&thaw_mark(meta, ws)))
        .filter(|at| *at >= cutoff);

    began.is_some_and(|began| {
        // a record older than the start is the previous session's
        modified(&agent_state_path(meta, ws)).is_none_or(|at| at < began)
            || matches!(recorded(meta, ws).as_deref(), Some("empty" | "idle"))
    })
}

/// The workspaces working now; an idle, stuck or CI-waiting one is not active.
///
/// One counts when it is not iceboxed, being removed, admin or review, and has Claude or a subagent working, a check
/// queued or running, or was just created or thawed.
#[must_use]
pub fn active(root: &Path, meta: &Path, now_ms: u64) -> BTreeSet<String> {
    let cutoff = now_ms.saturating_sub(STARTING_MS);
    let now = crate::f64_from_u64(now_ms);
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
            // a background shell alone is not work, so no pid is probed
            let busy = || {
                agent_detail(meta, ws, now, &|_| false).is_some_and(|agent| {
                    agent.state == "busy"
                        || (agent.agents > 0 && !matches!(agent.state.as_str(), "end" | "login"))
                })
            };
            let checking = || queued.contains(*ws) && recorded(meta, ws).as_deref() != Some("end");

            !skipped && (checking() || busy() || starting(root, meta, ws, cutoff))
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
        // far past the folders' creation, so only a thaw makes a workspace recent
        let now = 4_000_000_000_000_u64;
        let age = |file: &str, at: u64| {
            fs::File::options()
                .write(true)
                .open(meta.join(file))
                .expect("open")
                .set_modified(UNIX_EPOCH + Duration::from_millis(at))
                .expect("mtime");
        };
        let agent = |ws: &str, state: &str, at: u64| {
            let file = format!("agent/{ws}.json");

            put(
                &meta,
                &file,
                &json!({ "state": state, "at": at, "bg": [1] }).to_string(),
            );
            age(&file, at);
        };

        put(
            &meta,
            "state.json",
            &json!({ "workspaces": {
                "busy": {}, "delegating": {}, "fanned": {}, "queued": {}, "asking": {}, "done": {}, "stale": {},
                "gone": {}, "iced": { "iceboxed": true }, "admin": { "admin": true },
                "review": { "review": {} }, "thawed": {}, "opened": {}, "left": {}, "unused": {},
            }})
            .to_string(),
        );
        for ws in ["busy", "iced", "admin", "review"] {
            agent(ws, "busy", now - 1_000);
        }
        agent("delegating", "done", now - 1_000);
        put(&meta, "agent/delegating.sub/a", "");
        age("agent/delegating.sub/a", now - 1_000);
        agent("fanned", "waiting", now - 1_000);
        put(&meta, "agent/fanned.sub/a", "");
        age("agent/fanned.sub/a", now - 1_000);
        agent("queued", "done", now - 1_000);
        agent("asking", "waiting", now - 1_000);
        agent("done", "done", now - 1_000);
        agent("stale", "busy", now - 3_600_000);
        agent("gone", "end", now - 1_000);
        for ws in ["queued", "gone"] {
            put(
                &meta,
                &format!("check-queue/{ws}.json"),
                &json!({ "ws": ws }).to_string(),
            );
        }
        // thawed over an ended session, opened and not prompted, thawed then stopped, thawed long ago
        for (ws, thawed) in [
            ("thawed", now - 1_000),
            ("opened", now - 2_000),
            ("left", now - 2_000),
            ("unused", now - 600_000),
        ] {
            mark_thawed(&meta, ws).expect("mark");
            age(&format!("thawed/{ws}"), thawed);
        }
        agent("thawed", "end", now - 2_000);
        agent("opened", "idle", now - 1_000);
        agent("left", "done", now - 1_000);

        assert_eq!(
            active(dir.path(), &meta, now)
                .into_iter()
                .collect::<Vec<_>>(),
            ["busy", "delegating", "fanned", "opened", "queued", "thawed"]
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
