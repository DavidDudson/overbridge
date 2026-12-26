//! What obd reads, and by whom: one `work` line per rebuild, view build, pass and child, and an `io` line a minute
//! with the biggest readers and what no source accounts for. Also the requests being answered now, for `/status`.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant};

use ob_proc::io::{IO_REPORT_ENV, Io, rss_bytes, take_report};
use serde_json::{Value, json};

/// How often the `io` line is written.
const WINDOW: Duration = Duration::from_secs(60);
/// The sources the `io` line names.
const TOP: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct Tally {
    runs: u64,
    read: u64,
}

#[derive(Debug)]
struct Window {
    since: Instant,
    start: Io,
    sources: BTreeMap<String, Tally>,
}

static WINDOW_NOW: LazyLock<Mutex<Window>> = LazyLock::new(|| {
    Mutex::new(Window {
        since: Instant::now(),
        start: Io::process(),
        sources: BTreeMap::new(),
    })
});

fn count(source: String, read: u64) {
    let mut window = WINDOW_NOW.lock().unwrap_or_else(PoisonError::into_inner);
    let tally = window.sources.entry(source).or_default();
    tally.runs = tally.runs.saturating_add(1);
    tally.read = tally.read.saturating_add(read);
    drop(window);
}

fn millis(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// Run `work` on this thread and log what it took. Bytes it has other threads read land in the `io` line's
/// `unmetered`.
pub(crate) fn measure<T>(kind: &str, name: &str, work: impl FnOnce() -> T) -> T {
    let (started, rss_before, before) = (Instant::now(), rss_bytes(), Io::thread());
    let out = work();
    let used = Io::thread().since(before);
    tracing::info!(
        kind,
        name,
        ms = millis(started),
        read = used.read,
        disk = used.disk,
        rss_before,
        rss_after = rss_bytes(),
        "work"
    );
    count(format!("{kind}/{name}"), used.read);

    out
}

/// [`measure`] on a blocking thread.
pub(crate) fn blocking<T: Send + 'static>(
    kind: &'static str,
    name: String,
    work: impl FnOnce() -> T + Send + 'static,
) -> tokio::task::JoinHandle<T> {
    tokio::task::spawn_blocking(move || measure(kind, &name, work))
}

/// [`measure`] without the line, for work too frequent to log each time.
pub(crate) fn tally<T>(source: &str, work: impl FnOnce() -> T) -> T {
    let before = Io::thread();
    let out = work();
    count(source.to_owned(), Io::thread().since(before).read);

    out
}

/// Ask a child `ob` to say what it read; its stderr must be piped and given to [`child`].
pub(crate) fn ask(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    cmd.env(IO_REPORT_ENV, std::process::id().to_string())
}

/// Log one finished child and take its report out of `stderr`. A child that was killed, or is no `ob`, has none.
pub(crate) fn child(name: &str, started: Instant, stderr: &mut Vec<u8>) {
    let used = take_report(stderr);
    tracing::info!(
        kind = "child",
        name,
        ms = millis(started),
        read = used.map(|io| io.read),
        disk = used.map(|io| io.disk),
        rss = rss_bytes(),
        "work"
    );
    count(format!("child/{name}"), used.map_or(0, |io| io.read));
}

/// The biggest readers first, as `<source> x<runs> <bytes>`, and the bytes all sources add up to.
fn ranked(sources: &BTreeMap<String, Tally>) -> (String, u64) {
    let mut rows: Vec<(&String, &Tally)> = sources.iter().collect();
    rows.sort_by(|left, right| {
        right
            .1
            .read
            .cmp(&left.1.read)
            .then_with(|| left.0.cmp(right.0))
    });
    let top: Vec<String> = rows
        .iter()
        .take(TOP)
        .map(|(source, tally)| format!("{source} x{} {}", tally.runs, tally.read))
        .collect();
    let metered = rows
        .iter()
        .fold(0_u64, |sum, (_, tally)| sum.saturating_add(tally.read));

    (top.join(", "), metered)
}

/// Write what the daemon has spent of GitHub's budgets since the last call; nothing when it spent nothing.
pub(crate) fn write_spend(meta: &std::path::Path) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| u64::try_from(since.as_millis()).ok())
        .unwrap_or_default();

    if let Err(err) = ob_job::append_spend(meta, ob_meter::gh::ledger(), now) {
        tracing::warn!("could not record the GitHub spend: {err}");
    }
}

/// Write the `io` line once per [`WINDOW`].
pub(crate) fn summarize() {
    let mut window = WINDOW_NOW.lock().unwrap_or_else(PoisonError::into_inner);
    if window.since.elapsed() < WINDOW {
        return;
    }
    let now = Io::process();
    let done = std::mem::replace(
        &mut *window,
        Window {
            since: Instant::now(),
            start: now,
            sources: BTreeMap::new(),
        },
    );
    drop(window);
    let used = now.since(done.start);
    let (top, metered) = ranked(&done.sources);
    tracing::info!(
        secs = done.since.elapsed().as_secs(),
        read = used.read,
        disk = used.disk,
        unmetered = used.read.saturating_sub(metered),
        rss = rss_bytes(),
        top,
        "io"
    );
}

/// The requests being answered now.
#[derive(Debug, Default)]
pub(crate) struct InFlight {
    next: AtomicU64,
    open: Mutex<BTreeMap<u64, (String, String, Instant)>>,
}

/// Forgets its request when the answer is done, or the client goes and the future is dropped.
pub(crate) struct Answering<'a> {
    all: &'a InFlight,
    id: u64,
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        self.all.open().remove(&self.id);
    }
}

impl InFlight {
    fn open(&self) -> std::sync::MutexGuard<'_, BTreeMap<u64, (String, String, Instant)>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn enter(&self, method: &str, path: &str, now: Instant) -> Answering<'_> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.open()
            .insert(id, (method.to_owned(), path.to_owned(), now));

        Answering { all: self, id }
    }

    /// Oldest first.
    pub(crate) fn list(&self, now: Instant) -> Value {
        self.open()
            .values()
            .map(|(method, path, since)| {
                let ms = u64::try_from(now.saturating_duration_since(*since).as_millis())
                    .unwrap_or(u64::MAX);

                json!({ "method": method, "path": path, "ms": ms })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn the_io_line_names_the_biggest_reader_first_and_adds_them_up() {
        let tally = |runs, read| Tally { runs, read };
        let sources = BTreeMap::from([
            ("pass/usage".to_owned(), tally(6, 10)),
            ("child/top-refresh".to_owned(), tally(2, 300)),
        ]);

        assert_eq!(
            ranked(&sources),
            ("child/top-refresh x2 300, pass/usage x6 10".to_owned(), 310)
        );
    }

    #[test]
    fn a_request_is_listed_until_it_is_answered() {
        let all = InFlight::default();
        let start = Instant::now();
        let first = all.enter("GET", "/view/stats", start);
        let second = all.enter("POST", "/history", start);
        drop(second);
        let during = all.list(start + Duration::from_millis(40));
        drop(first);

        assert_eq!(
            (during, all.list(start)),
            (
                json!([{ "method": "GET", "path": "/view/stats", "ms": 40 }]),
                json!([])
            )
        );
    }
}
