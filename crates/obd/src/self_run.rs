//! Records obd's own requests and process into `<meta>/obd-stats`, and reads them back for the Perf view.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use ob_proc::io::{SelfUsage, self_usage};
use ob_proto::gui::perf::PerfOverbridge;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::events::Events;
use crate::self_stats::{self, RouteLine, Sample, Tally};

/// How often the process is sampled.
const SAMPLE: Duration = Duration::from_secs(10);
/// Samples between two writes of the routes' tallies.
const FLUSH_EVERY: u32 = 30;
const ROUTES_MAX_BYTES: u64 = 16 * 1024 * 1024;
const SAMPLES_MAX_BYTES: u64 = 16 * 1024 * 1024;

/// Tallies by the minute their requests were answered in, and route.
type Pending = BTreeMap<(i64, String), Tally>;
const MINUTE_MS: i64 = 60_000;
/// Most tallies held while they cannot be written; the oldest go first.
const HELD_MAX: usize = 10_000;

/// The tallies not yet written.
static PENDING: LazyLock<Mutex<Pending>> = LazyLock::new(Mutex::default);
/// Held while tallies move to disk and while a reply reads both, so each request is read once.
static LEDGER: Mutex<()> = Mutex::new(());

fn pending() -> MutexGuard<'static, Pending> {
    PENDING.lock().unwrap_or_else(PoisonError::into_inner)
}

fn routes_file(meta: &Path) -> PathBuf {
    meta.join("obd-stats").join("routes.jsonl")
}

fn samples_file(meta: &Path) -> PathBuf {
    meta.join("obd-stats").join("process.jsonl")
}

/// Count one answered request.
pub(crate) fn record(method: &str, path: &str, took: Duration, status: u16) {
    let route = self_stats::route_of(method, path);
    // a path no route starts with is a caller's word, so it is not a row
    let unrouted = route
        .split_once(' ')
        .is_some_and(|(_, path)| path == "/" || path.starts_with("/*"));
    if status == 404 && unrouted {
        return;
    }
    let ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
    let now = crate::perf_run::now_ms();
    pending()
        .entry((now.saturating_sub(now.rem_euclid(MINUTE_MS)), route))
        .or_default()
        .add(&Tally::of(ms, status >= 400));
}

fn lines_of(tallies: &Pending) -> Vec<RouteLine> {
    tallies
        .iter()
        .map(|((at, route), tally)| RouteLine {
            at: *at,
            route: route.clone(),
            tally: tally.clone(),
        })
        .collect()
}

fn ledger() -> MutexGuard<'static, ()> {
    LEDGER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// False when the rows did not reach the file.
fn append<T: Serialize>(file: &Path, rows: &[T], max_bytes: u64) -> bool {
    let lines: String = rows
        .iter()
        .filter_map(|row| serde_json::to_string(row).ok())
        .map(|line| line + "\n")
        .collect();
    if lines.is_empty() {
        return true;
    }
    let size = || std::fs::metadata(file).map_or(0, |found| found.len());
    let before = size();
    let Err(err) = ob_job::append_lines(file, &lines, max_bytes) else {
        return true;
    };
    tracing::warn!(error = %err, "could not record obd's own stats");

    // the trim after a write can fail too, and those rows are on disk
    let written = u64::try_from(lines.len()).unwrap_or(u64::MAX);
    if size() == before.saturating_add(written) {
        return true;
    }
    // a write cut short: drop its part, so the whole batch is written again
    cut_back(file, before);

    false
}

fn cut_back(file: &Path, len: u64) {
    let opened = std::fs::OpenOptions::new().write(true).open(file);
    if let Err(err) = opened.and_then(|held| held.set_len(len)) {
        tracing::warn!(error = %err, "could not drop a part-written stats row");
    }
}

/// Write the tallies held and start them again.
fn flush(meta: &Path) {
    let _ledger = ledger();
    // one lock, so a request recorded meanwhile stays for the next write
    let taken = std::mem::take(&mut *pending());
    let lines = lines_of(&taken);
    if !append(&routes_file(meta), &lines, ROUTES_MAX_BYTES) {
        let mut held = pending();
        for (key, tally) in taken {
            held.entry(key).or_default().add(&tally);
        }
        while held.len() > HELD_MAX {
            held.pop_first();
        }
        drop(held);
    }
}

fn sample_of(
    usage: SelfUsage,
    before: Option<(u64, Instant)>,
    now: Instant,
    started: Instant,
) -> Option<Sample> {
    let (cpu_before, then) = before?;
    let wall = now.saturating_duration_since(then).as_secs_f64() * 1000.0;
    let spent = Duration::from_millis(usage.cpu_ms.saturating_sub(cpu_before)).as_secs_f64();

    (wall > 0.0).then(|| Sample {
        at: crate::perf_run::now_ms(),
        cpu_pct: spent * 100_000.0 / wall,
        rss_bytes: usage.rss_bytes,
        threads: usage.threads,
        open_files: usage.open_files,
        uptime_ms: u64::try_from(now.saturating_duration_since(started).as_millis())
            .unwrap_or(u64::MAX),
    })
}

/// A reading's CPU time and clock, and whether a sample was written.
type Taken = ((u64, Instant), bool);

/// The sampling task of a serving daemon.
pub(crate) struct Recording(Option<(PathBuf, tokio::task::JoinHandle<()>)>);

impl Recording {
    pub(crate) fn start(meta: Option<&Path>, events: &Events) -> Self {
        Self(meta.map(|meta| {
            let task = tokio::spawn(run(meta.to_path_buf(), events.clone()));

            (meta.to_path_buf(), task)
        }))
    }

    /// End the sampling and write the tallies still held.
    pub(crate) async fn stop(self) {
        if let Some((meta, task)) = self.0 {
            task.abort();
            flush_off_thread(meta).await;
        }
    }
}

async fn flush_off_thread(meta: PathBuf) {
    if let Err(err) = tokio::task::spawn_blocking(move || flush(&meta)).await {
        tracing::warn!(error = %err, "could not record obd's own stats");
    }
}

/// One reading of the process, appended when there is an earlier one to compare with; true when it was.
fn take_sample(file: &Path, last: Option<(u64, Instant)>, started: Instant) -> Option<Taken> {
    let usage = self_usage()?;
    let now = Instant::now();
    let sample = sample_of(usage, last, now, started);
    let wrote = sample.is_some_and(|sample| append(file, &[sample], SAMPLES_MAX_BYTES));

    Some(((usage.cpu_ms, now), wrote))
}

/// Sample obd every [`SAMPLE`] and write the routes' tallies now and then, until the task is dropped.
async fn run(meta: PathBuf, events: Events) {
    let started = Instant::now();
    let mut every = tokio::time::interval(SAMPLE);
    let mut before: Option<(u64, Instant)> = None;
    let mut told = false;
    let mut ticks = 0_u32;
    loop {
        every.tick().await;
        let file = samples_file(&meta);
        let last = before;
        let taken = tokio::task::spawn_blocking(move || take_sample(&file, last, started)).await;
        let (read, wrote) = taken.ok().flatten().unzip();
        before = read;
        // once: a pane opened before the first sample would keep saying there is none
        if !told && wrote == Some(true) {
            events.publish("stats");
            told = true;
        }
        ticks = ticks.wrapping_add(1);
        if ticks.checked_rem(FLUSH_EVERY) == Some(0) {
            flush_off_thread(meta.clone()).await;
            // an open pane catches up as often as the counts reach disk, not on every sample
            events.publish("stats");
        }
    }
}

fn read_lines<T: DeserializeOwned>(file: &Path) -> Vec<T> {
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

/// obd's routes and process since `since` (epoch ms, 0 for all that is kept); the caller adds the commands.
#[must_use]
pub(crate) fn overbridge(meta: &Path, since: i64, now: i64) -> PerfOverbridge {
    let lines = {
        let _ledger = ledger();
        let mut lines: Vec<RouteLine> = read_lines(&routes_file(meta));
        lines.extend(lines_of(&pending()));
        lines
    };
    let samples: Vec<Sample> = read_lines(&samples_file(meta));

    PerfOverbridge {
        daemon: self_stats::daemon(&samples, since, now),
        requests: self_stats::requests(&lines, since),
        commands: None,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn a_failed_request_counts_as_an_error_and_an_unknown_path_not_at_all() {
        let meta = Path::new("/nonexistent");
        let took = Duration::from_millis(5);

        // no other test records DELETE, and the tallies are process-wide
        record("DELETE", "/status", took, 200);
        record("DELETE", "/status", took, 500);
        record("DELETE", "/status", took, 404);
        record("DELETE", "/nope", took, 404);

        let rows: Vec<(String, i64, i64)> = overbridge(meta, 0, 0)
            .requests
            .into_iter()
            .filter(|row| row.name.starts_with("DELETE "))
            .map(|row| (row.name, row.count, row.errors))
            .collect();
        assert_eq!(rows, [("DELETE /status".to_owned(), 3, 2)]);
    }
}
