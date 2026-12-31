//! The merged-PR sweep timer and `GET /sweep` in obd.
//!
//! Each daemon sweep beat takes the interval's claim (`mergeSweepAt` of `state.json`, once per
//! `MERGE_SWEEP_MS`, under the state lock, so a sidebar's fallback and another server skip), then
//! runs `overbridge top sweep` as a bounded child: it refreshes the stale caches through this
//! daemon's `/refresh/top`, then removes the workspaces whose PRs have merged. A sweep due while
//! one still runs is skipped, never stacked. Each run is recorded as a `sweep` job. `GET /sweep`
//! answers `{owner: true, runs, running, lastAt, lastMs, lastChecked, lastError?}`, which tells a
//! sidebar the server runs the sweep so it skips its own. `lastChecked` is always 0, as the sweep
//! runs in a child. A workspace whose refresh fails in the child is kept as it was.

use std::convert::Infallible;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_automation::Note;
use ob_fs::{LockPolicy, SystemPace};
use ob_meter::JobUse;
use ob_sweep::MERGE_SWEEP_MS;
use ob_watch::is_due;
use serde_json::{Map, Value, json};

use crate::export_run::ob_program;
use crate::files::meta_dir;
use crate::handler::Reply;
use crate::warm_run::Warm;

pub(crate) const ROUTE: &str = "/sweep";

/// How long one sweep may run before it is killed.
const CHILD_LIMIT: Duration = Duration::from_mins(10);

#[derive(Default)]
struct Stats {
    runs: u64,
    last_at: u64,
    last_ms: u64,
    last_error: Option<String>,
}

struct Inner {
    meta: PathBuf,
    root: PathBuf,
    program: OsString,
    stats: Mutex<Stats>,
    running: AtomicBool,
    warm: Warm,
}

#[derive(Clone)]
pub(crate) struct SweepHandle {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for SweepHandle {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("SweepHandle").finish_non_exhaustive()
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default()
}

impl SweepHandle {
    #[must_use]
    pub(crate) fn new(root: &Path, program: OsString) -> Self {
        Self {
            inner: Arc::new(Inner {
                meta: meta_dir(root),
                root: root.to_path_buf(),
                warm: Warm::new(root, program.clone()),
                program,
                stats: Mutex::new(Stats::default()),
                running: AtomicBool::new(false),
            }),
        }
    }

    /// Uses the `ob` binary the daemon finds.
    #[must_use]
    pub(crate) fn live(root: &Path) -> Self {
        Self::new(root, ob_program())
    }

    /// One beat of the timer: a background sweep when one is due. Cheap when nothing is.
    pub(crate) fn tick(&self) {
        let inner = Arc::clone(&self.inner);

        tokio::spawn(async move {
            inner.run_once(epoch_ms()).await;
        });
        // its own task: a build must never hold the sweep back
        let inner = Arc::clone(&self.inner);

        tokio::spawn(async move {
            inner.warm.run_once(std::time::Instant::now()).await;
        });
    }

    pub(crate) fn reply(&self) -> Reply {
        let (runs, last_at, last_ms, last_error) = {
            let stats = self
                .inner
                .stats
                .lock()
                .unwrap_or_else(PoisonError::into_inner);

            (
                stats.runs,
                stats.last_at,
                stats.last_ms,
                stats.last_error.clone(),
            )
        };
        let mut out = Map::new();

        out.insert("owner".to_owned(), Value::Bool(true));
        out.insert("runs".to_owned(), Value::from(runs));
        out.insert(
            "running".to_owned(),
            Value::Bool(self.inner.running.load(Ordering::SeqCst)),
        );
        out.insert("lastAt".to_owned(), Value::from(last_at));
        out.insert("lastMs".to_owned(), Value::from(last_ms));
        out.insert("lastChecked".to_owned(), Value::from(0_u64));
        if let Some(why) = last_error {
            out.insert("lastError".to_owned(), Value::from(why));
        }

        Reply::json(200, &Value::Object(out))
    }
}

/// Parses a duration such as `30s`, `1m` or `1m30s` to milliseconds; none for any other text.
fn parse_ms(text: &str) -> Option<u64> {
    let mut rest = text.trim();
    let mut total = 0_u64;

    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest.find(|found: char| !found.is_ascii_digit())?;
        let (count, tail) = rest.split_at(digits);
        let (unit, ms) = ["ms", "s", "m", "h", "d"]
            .into_iter()
            .zip([1_u64, 1_000, 60_000, 3_600_000, 86_400_000])
            .find(|(unit, _)| {
                tail.starts_with(unit) && (*unit != "m" || !tail.starts_with("ms"))
            })?;

        total = total.saturating_add(count.parse::<u64>().ok()?.saturating_mul(ms));
        rest = tail.strip_prefix(unit)?;
    }

    Some(total)
}

/// `life.sweep-interval` of the root config, read each beat so an edit holds at once; the default
/// when unset or unreadable, never below the beat.
fn interval_ms(root: &Path) -> u64 {
    ob_config::read_root_text(&root.join("config.yml"))
        .ok()
        .and_then(|text| ob_config::parse_yaml(&text, "config.yml").ok())
        .and_then(|top| {
            top.pointer("/life/sweep-interval")
                .and_then(Value::as_str)
                .and_then(parse_ms)
        })
        .unwrap_or(MERGE_SWEEP_MS)
        .max(
            crate::daemon::SWEEP_TICK
                .as_millis()
                .try_into()
                .unwrap_or(5_000),
        )
}

impl Inner {
    /// True once per `MERGE_SWEEP_MS`, claimed under the state lock.
    fn claim(&self, now: u64) -> Result<bool, String> {
        let every = interval_ms(&self.root);
        let state = self.meta.join("state.json");
        let lock = self.meta.join("state.lock");
        let claimed = ob_fs::update_json(
            &state,
            (&lock, LockPolicy::default()),
            &SystemPace,
            || json!({ "version": 1, "workspaces": {} }),
            |value: &mut Value| -> Result<bool, Infallible> {
                let at = value.get("mergeSweepAt").and_then(Value::as_u64);

                if !is_due(at, now, every) {
                    return Ok(false);
                }
                if let Some(object) = value.as_object_mut() {
                    object.insert("mergeSweepAt".to_owned(), Value::from(now));
                }

                Ok(true)
            },
        );

        claimed.map_err(|err| err.to_string())
    }

    async fn child(&self, args: &[&str]) -> Result<(), String> {
        ob_meter::count_spawn(&self.program, args);
        let mut cmd = tokio::process::Command::new(&self.program);

        cmd.args(args)
            .env("OVERBRIDGE_ROOT", &self.root)
            .env("OVERBRIDGE_CALLER", "daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let started = std::time::Instant::now();
        let child = crate::meter::ask(&mut cmd)
            .spawn()
            .map_err(|err| format!("could not start {}: {err}", self.program.to_string_lossy()))?;
        let mut out = tokio::time::timeout(CHILD_LIMIT, child.wait_with_output())
            .await
            .map_err(|_late| format!("sweep timed out after {} s", CHILD_LIMIT.as_secs()))?
            .map_err(|err| format!("sweep could not finish: {err}"))?;

        crate::meter::child(&args.join(" "), started, &mut out.stderr);
        let stderr = String::from_utf8_lossy(&out.stderr);

        // the child's own lines (one summary per pass, each refusal) are the sweep's only record
        for line in stderr.lines().filter(|line| !line.trim().is_empty()) {
            tracing::info!("{}: {line}", args.join(" "));
        }
        if out.status.success() {
            return Ok(());
        }

        Err(stderr
            .lines()
            .rev()
            .find(|line| !line.trim().is_empty())
            .map_or_else(|| format!("sweep failed: {}", out.status), str::to_owned))
    }

    /// True when a sweep ran.
    async fn run_once(&self, now: u64) -> bool {
        if self.running.swap(true, Ordering::SeqCst) {
            return false;
        }
        let claimed = self.claim(now);

        if !matches!(claimed, Ok(true)) {
            if let Err(why) = claimed {
                self.note(None, 0, Some(why));
            }
            self.running.store(false, Ordering::SeqCst);

            return false;
        }
        let before = JobUse::now();
        let started = std::time::Instant::now();
        let swept = self.child(&["top", "sweep"]).await;
        // the branch cull gates itself on `life.branches` (enabled, interval, dry-run-first)
        let culled = self.child(&["branches", "prune", "--auto"]).await;
        let done = swept.and(culled);
        let ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let record = ob_job::record("sweep", ms, done.is_ok(), now, JobUse::now().since(before));

        // a history that cannot be written must not stop the sweep
        ob_job::append(&self.meta, record, ob_job::JOB_HISTORY_MAX_BYTES).unwrap_or_default();
        if let Err(why) = &done {
            let why = why.clone();
            let log = ob_automation::root_log(&self.root, &self.meta);
            tokio::task::spawn_blocking(move || log.note(&Note::idle(("sweep", "child"), &why)))
                .await
                .unwrap_or_default();
        }
        self.note(Some(now), ms, done.err());
        self.running.store(false, Ordering::SeqCst);

        true
    }

    fn note(&self, started: Option<u64>, ms: u64, error: Option<String>) {
        let mut stats = self.stats.lock().unwrap_or_else(PoisonError::into_inner);

        if let Some(at) = started {
            stats.runs = stats.runs.saturating_add(1);
            stats.last_at = at;
            stats.last_ms = ms;
        }
        stats.last_error = error;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[rstest::rstest]
    #[case("1m", Some(60_000))]
    #[case("30s", Some(30_000))]
    #[case("1m30s", Some(90_000))]
    #[case("250ms", Some(250))]
    #[case("2h", Some(7_200_000))]
    #[case("", None)]
    #[case("60", None)]
    #[case("m", None)]
    #[case("5x", None)]
    fn a_duration_is_read_in_milliseconds(#[case] text: &str, #[case] want: Option<u64>) {
        assert_eq!(parse_ms(text), want);
    }

    #[test]
    fn the_interval_comes_from_the_root_config_and_never_drops_below_the_beat() {
        let dir = tempfile::tempdir().expect("tempdir");
        let read = |text: &str| {
            std::fs::write(dir.path().join("config.yml"), text).expect("config");
            interval_ms(dir.path())
        };

        assert_eq!(read("life:\n  sweep-interval: 5m\n"), 300_000);
        assert_eq!(read("life:\n  sweep-interval: 1s\n"), 5_000);
        assert_eq!(read("lsp:\n  enabled: false\n"), MERGE_SWEEP_MS);
    }

    fn root_with_state() -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let meta = meta_dir(dir.path());

        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), r#"{"version":1,"workspaces":{}}"#).expect("state");

        dir
    }

    #[tokio::test]
    async fn one_sweep_runs_per_interval_and_is_recorded() {
        let dir = root_with_state();
        let sweeper = SweepHandle::new(dir.path(), OsString::from("true"));
        let first = sweeper.inner.run_once(1_000_000).await;
        let soon = sweeper.inner.run_once(1_000_000 + MERGE_SWEEP_MS - 1).await;
        let later = sweeper.inner.run_once(1_000_000 + MERGE_SWEEP_MS).await;
        let state =
            std::fs::read_to_string(meta_dir(dir.path()).join("state.json")).expect("state");
        let jobs = std::fs::read_to_string(ob_job::path(&meta_dir(dir.path()))).expect("jobs");

        assert_eq!(
            (first, soon, later, jobs.lines().count()),
            (true, false, true, 2)
        );
        let written: Value = serde_json::from_str(&state).expect("json");

        assert_eq!(written["mergeSweepAt"], json!(1_060_000));
    }

    #[tokio::test]
    async fn a_failed_sweep_is_kept_as_the_last_error_and_served() {
        let dir = root_with_state();
        let sweeper = SweepHandle::new(dir.path(), OsString::from("false"));

        sweeper.inner.run_once(5_000_000).await;
        let reply = sweeper.reply();
        let body: Value = serde_json::from_str(&reply.body).expect("json");

        assert_eq!(
            (
                reply.status,
                body["owner"].clone(),
                body["runs"].clone(),
                body["running"].clone(),
                body["lastError"].is_string()
            ),
            (200, json!(true), json!(1), json!(false), true)
        );
    }
}
