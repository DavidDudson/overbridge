//! The GUI file watch in obd (port of `src/gui-watch-run.ts` and `src/gui-keys.ts`).
//!
//! It watches the meta dir's folders and publishes the view keys a write changes (`changed` frames), so the GUI reads a view when
//! it moves instead of polling. `keys_for_change` and `KeyBatch` are pure; on Linux a thread reads inotify (the `rustix` wrapper,
//! no new crate), elsewhere nothing is watched and the GUI polls its views, as it does for a folder that cannot be watched.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[cfg(any(target_os = "linux", test))]
/// The folders watched, relative to the meta dir (`""` is the meta dir itself).
const WATCHED_DIRS: [&str; 4] = ["", "agent", "requests", "turn"];

#[cfg(any(target_os = "linux", test))]
/// A burst of writes publishes each key once, this long after the first.
const BATCH: Duration = Duration::from_millis(50);

#[cfg(any(target_os = "linux", test))]
/// How long the watch thread waits for a write before looking at its stop flag.
const STOP_CHECK: Duration = Duration::from_millis(500);

#[cfg(any(target_os = "linux", test))]
/// `<ws>.json` or `<ws>.turn.json` for a workspace name without a dot (a dotted name is a sidecar such as `<ws>.launcher.json`).
fn agent_workspace(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".json")?;
    let ws = stem.strip_suffix(".turn").unwrap_or(stem);
    let mut chars = ws.chars();
    let first = chars.next()?;

    (first.is_ascii_alphanumeric()
        && chars.all(|next| next.is_ascii_alphanumeric() || matches!(next, '_' | '-')))
    .then_some(ws)
}

#[cfg(any(target_os = "linux", test))]
/// The view keys a change to `dir/name` makes stale; none for a file no view reads.
#[must_use]
fn keys_for_change(dir: &str, name: &str) -> Vec<String> {
    match dir {
        "" if name == "state.json" => vec!["sidebar".to_owned(), "review".to_owned()],
        "agent" => agent_workspace(name).map_or_else(Vec::new, |ws| {
            vec![format!("agent:{ws}"), "sidebar".to_owned()]
        }),
        "requests" if name.strip_suffix(".json").is_some() => vec!["requests".to_owned()],
        "turn" => name
            .strip_suffix(".ring.json")
            .filter(|ws| !ws.is_empty())
            .map_or_else(Vec::new, |ws| vec![format!("turns:{ws}")]),
        _ => Vec::new(),
    }
}

#[cfg(any(target_os = "linux", test))]
/// Keys waiting to publish: each once, `BATCH` after the first of a burst.
#[derive(Debug, Default)]
struct KeyBatch {
    held: Vec<String>,
    due: Option<Instant>,
}

#[cfg(any(target_os = "linux", test))]
impl KeyBatch {
    /// Hold `keys` (a key already held stays once).
    fn add(&mut self, keys: Vec<String>, now: Instant) {
        for key in keys {
            if !self.held.contains(&key) {
                self.held.push(key);
            }
        }
        if self.due.is_none() && !self.held.is_empty() {
            self.due = now.checked_add(BATCH);
        }
    }

    /// How long until the held keys are due; none when nothing is held.
    #[must_use]
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.due.map(|due| due.saturating_duration_since(now))
    }

    /// The keys to publish now: all of them once `BATCH` has passed since the first, else none.
    fn take_due(&mut self, now: Instant) -> Vec<String> {
        if self.due.is_some_and(|due| now >= due) {
            self.due = None;

            return std::mem::take(&mut self.held);
        }

        Vec::new()
    }
}

/// The running watch; dropping it stops the thread.
#[derive(Debug)]
pub struct GuiWatch {
    stop: Arc<AtomicBool>,
}

impl Drop for GuiWatch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Watch the meta dir `meta` and call `publish` with each key a write changes.
#[must_use]
pub fn start(meta: &Path, publish: Arc<dyn Fn(&str) + Send + Sync>) -> GuiWatch {
    let stop = Arc::new(AtomicBool::new(false));

    #[cfg(target_os = "linux")]
    {
        let (meta, flag) = (meta.to_path_buf(), Arc::clone(&stop));

        if let Err(err) = std::thread::Builder::new()
            .name("obd-gui-watch".to_owned())
            .spawn(move || linux::run(&meta, publish.as_ref(), &flag))
        {
            tracing::warn!("gui watch: could not start: {err}");
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _unused = (meta, publish);
    }

    GuiWatch { stop }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::mem::MaybeUninit;
    use std::os::fd::OwnedFd;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::inotify::{CreateFlags, Reader, WatchFlags, add_watch, init};
    use rustix::time::Timespec;

    use super::{KeyBatch, STOP_CHECK, WATCHED_DIRS, keys_for_change};

    /// Every kind of change Node's `fs.watch` reports on Linux, for a folder's entries.
    const CHANGES: WatchFlags = WatchFlags::CREATE
        .union(WatchFlags::MODIFY)
        .union(WatchFlags::ATTRIB)
        .union(WatchFlags::DELETE)
        .union(WatchFlags::MOVED_FROM)
        .union(WatchFlags::MOVED_TO);

    /// The inotify object and which folder each watch is for. A folder that cannot be watched is skipped: the GUI polls its view.
    fn open(meta: &Path) -> Option<(OwnedFd, HashMap<i32, &'static str>)> {
        let fd = init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)
            .map_err(|err| tracing::warn!("gui watch: inotify is not available: {err}"))
            .ok()?;
        let mut dirs = HashMap::new();

        for dir in WATCHED_DIRS {
            let path = meta.join(dir);
            let added = std::fs::create_dir_all(&path)
                .map_err(|err| err.to_string())
                .and_then(|()| add_watch(&fd, &path, CHANGES).map_err(|err| err.to_string()));

            match added {
                Ok(watch) => {
                    dirs.insert(watch, dir);
                }
                Err(err) => tracing::warn!("gui watch: cannot watch {}: {err}", path.display()),
            }
        }

        Some((fd, dirs))
    }

    /// Wait up to `wait` for a change.
    fn ready(fd: &OwnedFd, wait: Duration) -> bool {
        let limit = Timespec {
            tv_sec: 0,
            tv_nsec: i64::try_from(wait.as_nanos()).unwrap_or(0),
        };
        let mut fds = [PollFd::new(fd, PollFlags::IN)];

        poll(&mut fds, Some(&limit)).is_ok_and(|count| count > 0)
    }

    /// Hold the keys of every change waiting to be read.
    fn drain(
        fd: &OwnedFd,
        buf: &mut [MaybeUninit<u8>],
        dirs: &HashMap<i32, &'static str>,
        batch: &mut KeyBatch,
    ) {
        let mut reader = Reader::new(fd, buf);

        while let Ok(event) = reader.next() {
            let name = event.file_name().and_then(|name| name.to_str().ok());

            if let (Some(dir), Some(name)) = (dirs.get(&event.wd()), name) {
                batch.add(keys_for_change(dir, name), Instant::now());
            }
        }
    }

    pub(super) fn run(meta: &Path, publish: &(dyn Fn(&str) + Send + Sync), stop: &AtomicBool) {
        let Some((fd, dirs)) = open(meta) else {
            return;
        };
        let mut batch = KeyBatch::default();
        let mut buf = [MaybeUninit::<u8>::uninit(); 4096];

        while !stop.load(Ordering::Relaxed) {
            let wait = batch
                .wait(Instant::now())
                .map_or(STOP_CHECK, |left| left.min(STOP_CHECK));

            if ready(&fd, wait) {
                drain(&fd, &mut buf, &dirs, &mut batch);
            }
            for key in batch.take_due(Instant::now()) {
                publish(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case("", "state.json", &["sidebar", "review"])]
    #[case("", "other.json", &[])]
    #[case("agent", "ws1.json", &["agent:ws1", "sidebar"])]
    #[case("agent", "ws1.turn.json", &["agent:ws1", "sidebar"])]
    #[case("agent", "ws1.launcher.json", &[])]
    #[case("agent", "-bad.json", &[])]
    #[case("requests", "r1.json", &["requests"])]
    #[case("requests", "r1.tmp", &[])]
    #[case("turn", "ws1.ring.json", &["turns:ws1"])]
    #[case("turn", "ws1.json", &[])]
    #[case("elsewhere", "state.json", &[])]
    fn a_write_makes_stale_only_the_views_that_read_it(
        #[case] dir: &str,
        #[case] name: &str,
        #[case] keys: &[&str],
    ) {
        assert_eq!(keys_for_change(dir, name), keys);
    }

    #[test]
    fn a_burst_publishes_each_key_once_after_the_batch_window() {
        let start = Instant::now();
        let mut batch = KeyBatch::default();

        batch.add(vec!["sidebar".to_owned(), "review".to_owned()], start);
        batch.add(
            vec!["sidebar".to_owned()],
            start + Duration::from_millis(30),
        );

        assert_eq!(
            (
                batch.take_due(start + Duration::from_millis(49)),
                batch.take_due(start + Duration::from_millis(50)),
                batch.take_due(start + Duration::from_millis(500)),
            ),
            (
                Vec::<String>::new(),
                vec!["sidebar".to_owned(), "review".to_owned()],
                Vec::<String>::new()
            )
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_write_in_a_watched_folder_publishes_its_keys() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let tx = std::sync::Mutex::new(tx);
        let watch = start(
            dir.path(),
            Arc::new(move |key: &str| {
                let _sent = tx.lock().map(|tx| tx.send(key.to_owned()));
            }),
        );

        // the watch thread adds its watches a moment after `start`, so write until one reports
        std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
        let file = dir.path().join("agent").join("ws1.json");
        let mut seen = Vec::new();

        for attempt in 0..100 {
            std::fs::write(&file, format!("{{\"n\":{attempt}}}")).expect("write");
            if let Ok(key) = rx.recv_timeout(Duration::from_millis(100)) {
                seen.push(key);

                break;
            }
        }
        drop(watch);

        assert_eq!(seen, ["agent:ws1"]);
    }
}
