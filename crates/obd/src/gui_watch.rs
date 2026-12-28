//! The GUI file watch in obd.
//!
//! It watches the meta dir's folders and publishes the view keys a write changes (`changed` frames), so the GUI reads a view when
//! it moves instead of polling. `keys_for_change` and `KeyBatch` are pure; on Linux a thread reads inotify (the `rustix` wrapper,
//! no new crate), elsewhere a thread scans the same folders every `POLL` and publishes the keys of the files that appeared, changed
//! (modified time or size) or went, so a client on macOS gets events too, at most `POLL` late.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::artifact_watch;

/// The folders watched, relative to the meta dir (`""` is the meta dir itself).
const WATCHED_DIRS: [&str; 22] = [
    "",
    "agent",
    "armada",
    "automation",
    "holders",
    "context",
    "diff-panel",
    "check-queue",
    "history",
    "inbox",
    "decorators",
    "outcomes",
    "phase",
    "progress",
    "propose",
    "proposals",
    "requests",
    "review-asks",
    "review-drafts",
    "review-held",
    "review-progress",
    "turn",
];

/// A burst of writes publishes each key once, this long after the first.
const BATCH: Duration = Duration::from_millis(50);

const HISTORY_KEY: &str = "checks:history";

const HISTORY_GAP: Duration = Duration::from_secs(2);

/// How often the scan fallback (every host but Linux) looks at the watched folders.
#[cfg(not(target_os = "linux"))]
const POLL: Duration = Duration::from_secs(1);

/// How long the watch thread waits for a write before looking at its stop flag.
#[cfg(target_os = "linux")]
const STOP_CHECK: Duration = Duration::from_millis(500);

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

const COMPONENTS_KEY: &str = "components";

fn root_keys(name: &str) -> Vec<String> {
    match name {
        "state.json" => vec![
            "apps".to_owned(),
            "sidebar".to_owned(),
            "review".to_owned(),
            "prs:reviews".to_owned(),
            "requests".to_owned(),
            "agent:@root".to_owned(),
        ],
        "worklist-guesses.json" | "level-mapping.json" => vec!["worklist".to_owned()],
        "silenced.json" | "mentions.json" => vec![
            "worklist".to_owned(),
            "prs:prs".to_owned(),
            "prs:reviews".to_owned(),
        ],
        "limits.json" | "reclaim.json" => vec!["sidebar".to_owned()],
        "main-ci.json" => vec!["sidebar".to_owned(), "repos".to_owned()],
        "unreleased.json" => vec!["repos".to_owned()],
        "releases.json" => vec!["releases".to_owned()],
        ob_fs::gui_focus::ASKED => vec!["focus".to_owned()],
        _ => Vec::new(),
    }
}

/// Whether `name` is the workspaces list's record of a decorator, and not one of its sidecars or another list's.
fn is_decorator_record(name: &str) -> bool {
    name.strip_suffix(".json").is_some_and(|stem| {
        !stem.starts_with('.')
            && !stem.contains('@')
            && ![".input", ".started", ".refresh"]
                .iter()
                .any(|sidecar| stem.ends_with(sidecar))
    })
}

/// The views that draw a workspace's steps.
fn step_keys(ws: &str) -> Vec<String> {
    vec!["sidebar".to_owned(), format!("top:{ws}")]
}

/// The view keys a change to `dir/name` makes stale; none for a file no view reads.
#[must_use]
fn keys_for_change(dir: &str, name: &str) -> Vec<String> {
    if records_a_build(dir, name) {
        return vec![COMPONENTS_KEY.to_owned()];
    }

    view_keys(dir, name)
}

/// An MCP server's marker or a holder's files.
fn records_a_build(dir: &str, name: &str) -> bool {
    matches!(
        (dir, name.rsplit_once('.')),
        ("agent", Some((_, "mcp"))) | ("holders", Some((_, "id" | "ver")))
    )
}

fn has_extension(name: &str, extensions: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|found| extensions.iter().any(|one| found == *one))
}

fn finished_keys(ws: &str) -> Vec<String> {
    vec!["finished".to_owned(), format!("finished:{ws}")]
}

fn proposal_keys(ws: &str) -> Vec<String> {
    let mut keys = vec!["proposals".to_owned()];
    keys.extend(step_keys(ws));

    keys
}

fn held_keys(ws: &str) -> Vec<String> {
    let held = (!ws.is_empty() && !ws.starts_with('.')).then(|| format!("held:{ws}"));

    std::iter::once("prs:reviews".to_owned())
        .chain(held)
        .collect()
}

fn log_keys(dir: &str, name: &str) -> Vec<String> {
    if dir == "history" {
        // a workspace's check results are among its artifacts
        let results = name.strip_suffix(".jsonl").map(artifact_watch::keys_of);

        return std::iter::once(HISTORY_KEY.to_owned())
            .chain(results.into_iter().flatten())
            .collect();
    }
    // the lock is taken by every write, which also changes a log file
    has_extension(name, &["json", "jsonl"])
        .then(|| "automation".to_owned())
        .into_iter()
        .collect()
}

fn view_keys(dir: &str, name: &str) -> Vec<String> {
    match dir {
        "" => root_keys(name),
        "agent" | "context" if matches!(name, "@root.json" | "@root.turn.json") => {
            vec!["agent:@root".to_owned()]
        }
        "agent" => name.strip_suffix(".relaunch.json").map_or_else(
            || {
                agent_workspace(name).map_or_else(Vec::new, |ws| {
                    vec![format!("agent:{ws}"), "sidebar".to_owned()]
                })
            },
            |ws| vec![format!("agent:{ws}")],
        ),
        "decorators" if is_decorator_record(name) => vec!["sidebar".to_owned()],
        "decorators" if name.ends_with("@tickets.json") || name.ends_with(".refresh.json") => {
            vec!["worklist".to_owned()]
        }
        "armada" if Path::new(name).extension() == Some("json".as_ref()) => {
            vec!["armadas".to_owned(), "sidebar".to_owned()]
        }
        "inbox" if agent_workspace(name).is_some() => vec!["sidebar".to_owned()],
        "outcomes" => agent_workspace(name).map_or_else(Vec::new, finished_keys),
        "propose" => agent_workspace(name).map_or_else(Vec::new, proposal_keys),
        // what a workspace's step list is read from
        "phase" | "progress" => agent_workspace(name).map_or_else(Vec::new, step_keys),
        "history" | "automation" => log_keys(dir, name),
        "requests" | "proposals" if name.strip_suffix(".json").is_some() => {
            vec!["requests".to_owned()]
        }
        "check-queue" if name == "order.state" || name.strip_suffix(".json").is_some() => {
            vec!["checks".to_owned(), "checks:queue".to_owned()]
        }
        // a review workspace is named after its repo, which may hold a dot
        "review-held" => name.strip_suffix(".json").map_or_else(Vec::new, held_keys),
        "review-progress" | "review-asks" | "review-drafts" => keys_for_change("review-held", name),
        "diff-panel" => name
            .strip_suffix(".json")
            .filter(|ws| !ws.is_empty() && !ws.starts_with('.'))
            .map_or_else(Vec::new, |ws| vec![format!("diff-panel:{ws}")]),
        "turn" => name
            .strip_suffix(".ring.json")
            .filter(|ws| !ws.is_empty())
            .map_or_else(Vec::new, |ws| vec![format!("turns:{ws}")]),
        _ => Vec::new(),
    }
}

fn keys_in(meta: &Path, dir: &str, name: &str) -> Vec<String> {
    let mut keys = keys_for_change(dir, name);
    if dir.is_empty() && name == "state.json" {
        keys.extend(agent_views(meta));
    }
    if dir == "agent"
        && let Some(stem) = name.strip_suffix(".json")
        && let ws = stem.strip_suffix(".turn").unwrap_or(stem)
        && let file = format!("{ws}.json")
        && meta.join("review-progress").join(&file).is_file()
    {
        keys.extend(keys_for_change("review-held", &file));
    }

    keys
}

fn agent_views(meta: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(meta.join("agent")) else {
        return Vec::new();
    };

    entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter_map(|name| agent_workspace(&name).map(str::to_owned))
        .flat_map(|ws| [format!("agent:{ws}"), format!("top:{ws}")])
        .collect()
}

fn hold(keys: &mut Vec<String>, key: String) {
    if !keys.contains(&key) {
        keys.push(key);
    }
}

/// Keys waiting to publish: each once, `BATCH` after the first of a burst.
#[derive(Debug, Default)]
struct KeyBatch {
    held: Vec<String>,
    due: Option<Instant>,
    /// Keys a busy agent's history writes make stale, published together.
    slow: Vec<String>,
    history_due: Option<Instant>,
    history_sent: Option<Instant>,
}

impl KeyBatch {
    /// Hold `keys` (a key already held stays once).
    fn add(&mut self, keys: Vec<String>, now: Instant) {
        for key in keys {
            if key == HISTORY_KEY || key.split(':').next() == Some("artifacts") {
                hold(&mut self.slow, key);
                let spaced = self
                    .history_sent
                    .and_then(|sent| sent.checked_add(HISTORY_GAP));
                self.history_due = self
                    .history_due
                    .or_else(|| now.checked_add(BATCH).max(spaced));
            } else {
                hold(&mut self.held, key);
            }
        }
        if self.due.is_none() && !self.held.is_empty() {
            self.due = now.checked_add(BATCH);
        }
    }

    /// How long until the held keys are due; none when nothing is held.
    #[cfg(any(target_os = "linux", test))]
    #[must_use]
    fn wait(&self, now: Instant) -> Option<Duration> {
        self.due
            .into_iter()
            .chain(self.history_due)
            .min()
            .map(|due| due.saturating_duration_since(now))
    }

    /// The keys to publish now: all of them once `BATCH` has passed since the first, else none.
    fn take_due(&mut self, now: Instant) -> Vec<String> {
        let mut keys = if self.due.is_some_and(|due| now >= due) {
            self.due = None;
            std::mem::take(&mut self.held)
        } else {
            Vec::new()
        };
        if self.history_due.is_some_and(|due| now >= due) {
            self.history_due = None;
            self.history_sent = Some(now);
            keys.append(&mut self.slow);
        }

        keys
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
        let (meta, flag) = (meta.to_path_buf(), Arc::clone(&stop));

        if let Err(err) = std::thread::Builder::new()
            .name("obd-gui-scan".to_owned())
            .spawn(move || scan::run(&meta, publish.as_ref(), &flag))
        {
            tracing::warn!("gui watch: could not start: {err}");
        }
    }

    GuiWatch { stop }
}

/// The scan fallback: what `inotify` reports, found by looking at the folders again and again.
#[cfg(any(not(target_os = "linux"), test))]
mod scan {
    use std::collections::HashMap;
    use std::path::Path;
    use std::time::SystemTime;

    use super::{WATCHED_DIRS, artifact_watch, keys_in};

    /// What the scan keeps of a file: a write moves its modified time or its size.
    type Stamp = (Option<SystemTime>, u64);

    /// The files of `meta/dir` with their stamps.
    fn stamps(meta: &Path, dir: &'static str) -> Vec<((&'static str, String), Stamp)> {
        let Ok(entries) = std::fs::read_dir(meta.join(dir)) else {
            return Vec::new();
        };

        entries
            .flatten()
            .filter_map(|entry| {
                let meta = entry.metadata().ok().filter(std::fs::Metadata::is_file)?;
                let name = entry.file_name().into_string().ok()?;

                Some(((dir, name), (meta.modified().ok(), meta.len())))
            })
            .collect()
    }

    type Files = HashMap<(&'static str, String), Stamp>;

    type Notes = HashMap<(std::path::PathBuf, String), Stamp>;

    /// The files and folders of every artifact folder under `root`, with their stamps.
    fn notes(folders: &artifact_watch::Folders) -> Notes {
        folders
            .keys()
            .flat_map(|dir| {
                std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(move |entry| {
                        let meta = entry.metadata().ok()?;
                        let name = entry.file_name().into_string().ok()?;

                        Some(((dir.clone(), name), (meta.modified().ok(), meta.len())))
                    })
            })
            .collect()
    }

    /// The view keys of the artifact entries that moved between `seen` and `now`.
    fn keys_of_notes(folders: &artifact_watch::Folders, seen: &Notes, now: &Notes) -> Vec<String> {
        let changed = now
            .iter()
            .filter(|(file, stamp)| seen.get(*file) != Some(*stamp));
        let gone = seen.iter().filter(|(file, _)| !now.contains_key(*file));

        changed
            .chain(gone)
            .filter_map(|((dir, name), _)| Some((folders.get(dir)?, name, dir.join(name))))
            .flat_map(|(watches, name, path)| {
                artifact_watch::outcome(watches, name, path.is_dir()).keys
            })
            .collect()
    }

    /// The files in `now` that are new or differ from `seen`, and those of `seen` that are not in `now`.
    fn moved<'a>(
        seen: &'a Files,
        now: &'a Files,
    ) -> impl Iterator<Item = &'a (&'static str, String)> {
        let changed = now
            .iter()
            .filter(|(file, stamp)| seen.get(*file) != Some(*stamp));
        let gone = seen.iter().filter(|(file, _)| !now.contains_key(*file));

        changed.chain(gone).map(|(file, _)| file)
    }

    /// The view keys of the files that moved between `seen` and `now`.
    fn keys_of_moved(meta: &Path, seen: &Files, now: &Files) -> Vec<String> {
        moved(seen, now)
            .flat_map(|(dir, name)| keys_in(meta, dir, name))
            .collect()
    }

    /// The files seen by the last scan.
    #[derive(Debug, Default)]
    pub(super) struct Scanner {
        seen: Files,
        notes: Notes,
        folders: artifact_watch::Folders,
        primed: bool,
    }

    impl Scanner {
        /// The view keys, sorted and once each, of every file that appeared, changed or went since the last scan. The first scan only learns the
        /// files, since nothing has changed yet.
        pub(super) fn scan(&mut self, meta: &Path) -> Vec<String> {
            let mut now = HashMap::new();
            for dir in WATCHED_DIRS {
                now.extend(stamps(meta, dir));
            }

            let folders = meta.parent().map_or_default(artifact_watch::folders);
            let noted = notes(&folders);

            let mut keys = if self.primed {
                let mut keys = keys_of_moved(meta, &self.seen, &now);
                keys.extend(keys_of_notes(&folders, &self.notes, &noted));
                keys.extend(artifact_watch::moved(&self.folders, &folders));
                keys
            } else {
                Vec::new()
            };
            self.seen = now;
            self.notes = noted;
            self.folders = folders;
            self.primed = true;
            keys.sort();
            keys.dedup();

            keys
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[expect(
        clippy::disallowed_methods,
        reason = "the scan has no write event to wait on, on its own thread"
    )]
    pub(super) fn run(
        meta: &Path,
        publish: &(dyn Fn(&str) + Send + Sync),
        stop: &std::sync::atomic::AtomicBool,
    ) {
        use std::sync::atomic::Ordering;
        use std::time::Instant;

        let mut scanner = Scanner::default();
        let mut batch = super::KeyBatch::default();

        while !stop.load(Ordering::Relaxed) {
            batch.add(scanner.scan(meta), Instant::now());
            // a burst published once, as the inotify watch does
            std::thread::sleep(super::BATCH);
            for key in batch.take_due(Instant::now()) {
                publish(&key);
            }
            std::thread::sleep(super::POLL);
        }
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use std::collections::HashMap;
    use std::mem::MaybeUninit;
    use std::os::fd::OwnedFd;
    use std::os::unix::fs::DirBuilderExt as _;
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use rustix::event::{PollFd, PollFlags, poll};
    use rustix::fs::inotify::{CreateFlags, ReadFlags, Reader, WatchFlags, add_watch, init};
    use rustix::time::Timespec;

    use super::{KeyBatch, STOP_CHECK, WATCHED_DIRS, artifact_watch, keys_in};

    /// The artifact folders each watch is for.
    type Notes = HashMap<i32, Vec<artifact_watch::Watch>>;

    /// How often a rescan looks again for folders that appeared while it added watches.
    const SETTLE: usize = 4;

    /// The artifact folders followed now, and what each of their watches is for.
    struct Followed {
        folders: artifact_watch::Folders,
        notes: Notes,
    }

    fn add_all(fd: &OwnedFd, folders: &artifact_watch::Folders) -> Notes {
        folders
            .iter()
            .fold(Notes::new(), |mut notes, (dir, watches)| {
                match add_watch(fd, dir, CHANGES) {
                    // two paths may name one folder
                    Ok(watch) => notes.entry(watch).or_default().extend(watches.clone()),
                    Err(err) => tracing::debug!("gui watch: cannot watch {}: {err}", dir.display()),
                }

                notes
            })
    }

    /// Watch the artifact folders under `meta`'s root as they are now. Adding a folder that is
    /// already watched gives back its watch.
    fn follow(meta: &Path, fd: &OwnedFd) -> Followed {
        let plan = || meta.parent().map_or_default(artifact_watch::folders);
        let mut folders: artifact_watch::Folders = plan();
        let mut notes = add_all(fd, &folders);

        for _ in 1..SETTLE {
            let again = plan();
            if again == folders {
                break;
            }
            folders = again;
            notes = add_all(fd, &folders);
        }

        Followed { folders, notes }
    }

    /// Every kind of change to a folder's entries.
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
            // holder sockets and ids are private
            let mode = if dir == "holders" { 0o700 } else { 0o777 };
            let added = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(mode)
                .create(&path)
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

    /// Hold the keys of every change waiting to be read; true when the artifact folders to watch
    /// may have changed.
    fn drain(
        meta: &Path,
        fd: &OwnedFd,
        buf: &mut [MaybeUninit<u8>],
        (dirs, notes): (&HashMap<i32, &'static str>, &Notes),
        batch: &mut KeyBatch,
    ) -> bool {
        let mut reader = Reader::new(fd, buf);
        let mut rescan = false;

        while let Ok(event) = reader.next() {
            // the folder of this watch is gone, and may be back under the same name
            if event.events().contains(ReadFlags::IGNORED)
                && let Some(watches) = notes.get(&event.wd())
            {
                let gone = watches.iter().filter_map(|watch| match watch {
                    artifact_watch::Watch::Files(ws) => Some(artifact_watch::keys_of(ws)),
                    artifact_watch::Watch::Child(_) => None,
                });
                batch.add(gone.flatten().collect(), Instant::now());
                rescan = true;
            }
            let Some(name) = event.file_name().and_then(|name| name.to_str().ok()) else {
                continue;
            };

            if let Some(dir) = dirs.get(&event.wd()) {
                batch.add(keys_in(meta, dir, name), Instant::now());
                rescan |= dir.is_empty() && name == "state.json";
            }
            if let Some(watches) = notes.get(&event.wd()) {
                let is_dir = event.events().contains(ReadFlags::ISDIR);
                let found = artifact_watch::outcome(watches, name, is_dir);
                batch.add(found.keys, Instant::now());
                rescan |= found.rescan;
            }
        }

        rescan
    }

    pub(super) fn run(meta: &Path, publish: &(dyn Fn(&str) + Send + Sync), stop: &AtomicBool) {
        let Some((fd, dirs)) = open(meta) else {
            return;
        };
        let mut batch = KeyBatch::default();
        let mut buf = [MaybeUninit::<u8>::uninit(); 4096];
        let mut followed = follow(meta, &fd);

        while !stop.load(Ordering::Relaxed) {
            let wait = batch
                .wait(Instant::now())
                .map_or(STOP_CHECK, |left| left.min(STOP_CHECK));

            if ready(&fd, wait) && drain(meta, &fd, &mut buf, (&dirs, &followed.notes), &mut batch)
            {
                let now = follow(meta, &fd);
                let moved = artifact_watch::moved(&followed.folders, &now.folders);
                batch.add(moved, Instant::now());
                followed = now;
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
    #[case(
        "",
        "state.json",
        &["apps", "sidebar", "review", "prs:reviews", "requests", "agent:@root"]
    )]
    #[case("", "silenced.json", &["worklist", "prs:prs", "prs:reviews"])]
    #[case("", "mentions.json", &["worklist", "prs:prs", "prs:reviews"])]
    #[case("", "worklist-guesses.json", &["worklist"])]
    #[case("", "level-mapping.json", &["worklist"])]
    #[case("", "limits.json", &["sidebar"])]
    #[case("", "main-ci.json", &["sidebar", "repos"])]
    #[case("", "reclaim.json", &["sidebar"])]
    #[case("", "gui-focus.json", &["focus"])]
    #[case("", "gui-current.json", &[])]
    #[case("armada", "night.json", &["armadas", "sidebar"])]
    #[case("armada", "night.lock", &[])]
    #[case("review-held", "ws1.json", &["prs:reviews", "held:ws1"])]
    #[case("review-held", "ws1.json.tmp", &[])]
    #[case("review-asks", "ws1.json", &["prs:reviews", "held:ws1"])]
    #[case("", "other.json", &[])]
    #[case("agent", "ws1.json", &["agent:ws1", "sidebar"])]
    #[case("agent", "ws1.turn.json", &["agent:ws1", "sidebar"])]
    #[case("agent", "ws1.launcher.json", &[])]
    #[case("agent", "ws1.mcp", &["components"])]
    #[case("holders", "1a.ver", &["components"])]
    #[case("holders", "1a.spec", &[])]
    #[case("agent", "ws1.relaunch.json", &["agent:ws1"])]
    #[case("agent", "-bad.json", &[])]
    #[case("agent", "@root.json", &["agent:@root"])]
    #[case("agent", "@root.turn.json", &["agent:@root"])]
    #[case("context", "@root.json", &["agent:@root"])]
    #[case("context", "ws1.json", &[])]
    #[case("inbox", "ws1.json", &["sidebar"])]
    #[case("inbox", "ws1.json.tmp", &[])]
    #[case("automation", "events.1.jsonl", &["automation"])]
    #[case("automation", "idle-open.json", &["automation"])]
    #[case("automation", "lock", &[])]
    #[case("outcomes", "ws1.json", &["finished", "finished:ws1"])]
    #[case("propose", "ws1.json", &["proposals", "sidebar", "top:ws1"])]
    #[case("progress", "ws1.json", &["sidebar", "top:ws1"])]
    #[case("phase", "ws1.json", &["sidebar", "top:ws1"])]
    #[case("progress", "ws1.json.tmp", &[])]
    #[case("propose", "ws1.json.tmp", &[])]
    #[case("requests", "r1.json", &["requests"])]
    #[case("proposals", "r1.json", &["requests"])]
    #[case("proposals", "decide.lock", &[])]
    #[case("requests", "r1.tmp", &[])]
    #[case("check-queue", "000000000000001-2.json", &["checks", "checks:queue"])]
    #[case("check-queue", "order.state", &["checks", "checks:queue"])]
    #[case("check-queue", ".order.state.tmp", &[])]
    #[case("inbox", "ws1.json", &["sidebar"])]
    #[case("decorators", "a.b.json", &["sidebar"])]
    #[case("decorators", "a.started.json", &[])]
    #[case("decorators", "a@tickets.json", &["worklist"])]
    #[case("decorators", "a@tickets.started.json", &[])]
    #[case("decorators", "a.refresh.json", &["worklist"])]
    #[case("top", "ws1.json", &[])]
    #[case(
        "review-held",
        "app.js-review-3.json",
        &["prs:reviews", "held:app.js-review-3"]
    )]
    #[case("diff-panel", "ws1.json", &["diff-panel:ws1"])]
    #[case("diff-panel", "ws1.edits.jsonl", &[])]
    #[case("turn", "ws1.ring.json", &["turns:ws1"])]
    #[case("turn", "ws1.json", &[])]
    #[case("check-queue", "000000000001000-7.json.tmp", &[])]
    #[case("history", "ws1.jsonl", &["checks:history", "artifacts:ws1", "artifacts"])]
    #[case("elsewhere", "state.json", &[])]
    fn a_write_makes_stale_only_the_views_that_read_it(
        #[case] dir: &str,
        #[case] name: &str,
        #[case] keys: &[&str],
    ) {
        assert_eq!(keys_for_change(dir, name), keys);
    }

    #[test]
    fn an_agent_write_rereads_the_review_while_its_panel_runs() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("review-progress")).expect("folder");
        std::fs::write(dir.path().join("review-progress/ws1.json"), "{}").expect("write");

        assert_eq!(
            keys_in(dir.path(), "agent", "ws1.json"),
            ["agent:ws1", "sidebar", "prs:reviews", "held:ws1"]
        );
        std::fs::write(dir.path().join("review-progress/review-a.b-1.json"), "{}").expect("write");
        assert_eq!(
            keys_in(dir.path(), "agent", "review-a.b-1.turn.json"),
            ["prs:reviews", "held:review-a.b-1"]
        );
        assert_eq!(
            keys_in(dir.path(), "agent", "ws2.json"),
            ["agent:ws2", "sidebar"]
        );
        std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
        std::fs::write(dir.path().join("agent/ws1.json"), "{}").expect("write");
        let state = keys_in(dir.path(), "", "state.json");
        assert!(state.contains(&"top:ws1".to_owned()), "{state:?}");
    }

    #[test]
    fn the_scan_names_the_keys_of_files_that_appear_change_and_go() {
        let dir = tempfile::tempdir().expect("tempdir");
        let agent = dir.path().join("agent");
        std::fs::create_dir_all(&agent).expect("agent dir");
        let mut scanner = scan::Scanner::default();
        let ws1 = vec!["agent:ws1".to_owned(), "sidebar".to_owned()];

        std::fs::write(agent.join("ws0.json"), "{}").expect("write");
        assert_eq!(
            scanner.scan(dir.path()),
            Vec::<String>::new(),
            "the first scan only learns"
        );
        assert_eq!(
            scanner.scan(dir.path()),
            Vec::<String>::new(),
            "nothing moved"
        );

        std::fs::write(agent.join("ws1.json"), "{}").expect("write");
        assert_eq!(scanner.scan(dir.path()), ws1, "a new file");

        std::fs::write(agent.join("ws1.json"), "{\"n\":1}").expect("write");
        assert_eq!(scanner.scan(dir.path()), ws1, "a file that grew");

        std::fs::remove_file(agent.join("ws1.json")).expect("remove");
        std::fs::write(dir.path().join("state.json"), "{}").expect("write");
        assert_eq!(
            scanner.scan(dir.path()),
            [
                "agent:@root",
                "agent:ws0",
                "agent:ws1",
                "apps",
                "prs:reviews",
                "requests",
                "review",
                "sidebar",
                "top:ws0"
            ],
            "a file that went, and the state file that came"
        );
        std::fs::write(dir.path().join("state.json"), "{\"n\":1}").expect("write");
        assert_eq!(
            scanner.scan(dir.path()),
            [
                "agent:@root",
                "agent:ws0",
                "apps",
                "prs:reviews",
                "requests",
                "review",
                "sidebar",
                "top:ws0"
            ],
            "a settings change reaches each agent view"
        );
        std::fs::write(agent.join("ws1.launcher.json"), "{}").expect("write");
        assert_eq!(
            scanner.scan(dir.path()),
            Vec::<String>::new(),
            "a file no view reads"
        );
    }

    #[test]
    fn history_publishes_at_most_once_per_gap_and_never_delays_other_keys() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let history = || vec!["checks:history".to_owned()];
        let mut batch = KeyBatch::default();

        batch.add(history(), start);
        assert_eq!(batch.take_due(at(50)), history());

        batch.add(history(), at(100));
        batch.add(vec!["sidebar".to_owned()], at(100));
        batch.add(history(), at(900));
        assert_eq!(batch.take_due(at(150)), ["sidebar"]);
        assert_eq!(batch.wait(at(150)), Some(Duration::from_millis(1900)));
        assert_eq!(batch.take_due(at(2049)), Vec::<String>::new());
        assert_eq!(batch.take_due(at(2050)), history());
        assert_eq!(batch.wait(at(2050)), None);
    }

    #[test]
    fn artifact_keys_wait_out_the_history_gap() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let keys = || vec!["artifacts:w1".to_owned(), "artifacts".to_owned()];
        let mut batch = KeyBatch::default();

        batch.add(keys(), start);
        assert_eq!(batch.take_due(at(50)), keys());

        batch.add(keys(), at(100));
        assert_eq!(batch.take_due(at(150)), Vec::<String>::new());
        assert_eq!(batch.take_due(at(2050)), keys());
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

    #[cfg(target_os = "linux")]
    #[test]
    fn an_artifact_in_a_folder_made_after_the_watch_started_is_published() {
        let root = tempfile::tempdir().expect("tempdir");
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(&meta).expect("meta");
        std::fs::write(meta.join("state.json"), r#"{"workspaces":{"w1":{}}}"#).expect("state");
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let tx = std::sync::Mutex::new(tx);
        let watch = start(
            &meta,
            Arc::new(move |key: &str| {
                let _sent = tx.lock().map(|tx| tx.send(key.to_owned()));
            }),
        );

        // the watch runs once a write in the meta dir reports
        for attempt in 0..100 {
            std::fs::write(meta.join("limits.json"), attempt.to_string()).expect("write");
            if rx.recv_timeout(Duration::from_millis(100)).is_ok() {
                break;
            }
        }
        let folder = meta.join("artifacts").join("w1");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(folder.join("1~plan-a.md"), "# A").expect("write");
        let published = std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(5)).ok())
            .any(|key| key == "artifacts:w1");
        drop(watch);

        assert!(published);
    }
}
