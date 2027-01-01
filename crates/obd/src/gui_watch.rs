//! The GUI file watch in obd.
//!
//! It watches the meta dir's folders and publishes the view keys a write changes (`changed` frames), so the GUI reads a view when
//! it moves instead of polling. `keys_for_change` and `KeyBatch` are pure; a thread reads `notify`'s native file events (inotify on
//! Linux, `FSEvents` on macOS).

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::artifact_watch;

/// The folders watched, relative to the meta dir (`""` is the meta dir itself).
const WATCHED_DIRS: [&str; 23] = [
    "",
    "agent",
    "armada",
    "automation",
    "holders",
    "context",
    "diff-panel",
    "findings",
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

/// How long the watch thread waits for a write before looking at its stop flag.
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
            "finished".to_owned(),
            "sidebar".to_owned(),
            "review".to_owned(),
            "prs:prs".to_owned(),
            "prs:reviews".to_owned(),
            "requests".to_owned(),
            "agent:@root".to_owned(),
            "departures".to_owned(),
            "repos".to_owned(),
            "settings".to_owned(),
            "labels".to_owned(),
            "work-index".to_owned(),
        ],
        "lineage.json" => vec!["work-index".to_owned()],
        "worklist-guesses.json" | "level-mapping.json" => vec!["worklist".to_owned()],
        "milestones.json" => vec!["milestones".to_owned()],
        "silenced.json" | "mentions.json" => vec![
            "worklist".to_owned(),
            "prs:prs".to_owned(),
            "prs:reviews".to_owned(),
        ],
        "limits.json" | "reclaim.json" => vec!["sidebar".to_owned()],
        "main-ci.json" => ["sidebar", "repos", "settings"].map(str::to_owned).to_vec(),
        "unreleased.json" => vec!["repos".to_owned(), "finished".to_owned()],
        "releases.json" => vec!["releases".to_owned()],
        ob_fs::gui_focus::ASKED => vec!["focus".to_owned()],
        _ => Vec::new(),
    }
}

/// The workspaces root, named from the meta dir inside it.
const ROOT_DIR: &str = "..";

fn prs_keys() -> Vec<String> {
    ["prs:prs", "prs:reviews"].map(str::to_owned).to_vec()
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
    vec![
        "finished".to_owned(),
        format!("finished:{ws}"),
        "labels".to_owned(),
    ]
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

fn decorator_keys(name: &str) -> Vec<String> {
    let worklist = || vec!["worklist".to_owned()];
    match name {
        _ if is_decorator_record(name) => vec!["sidebar".to_owned()],
        _ if name.ends_with("@tickets.json") => worklist(),
        _ if name.ends_with("@prs.json") => prs_keys(),
        _ if name.ends_with(".refresh.json") => [worklist(), prs_keys()].concat(),
        _ => Vec::new(),
    }
}

fn agent_keys(name: &str) -> Vec<String> {
    if name.ends_with(".launcher.json") {
        // the Mods page says which running agents still wait for a choice
        return vec!["settings".to_owned()];
    }
    name.strip_suffix(".relaunch.json").map_or_else(
        || {
            agent_workspace(name).map_or_else(Vec::new, |ws| {
                vec![
                    format!("agent:{ws}"),
                    "sidebar".to_owned(),
                    "prs:prs".to_owned(),
                ]
            })
        },
        |ws| vec![format!("agent:{ws}")],
    )
}

fn view_keys(dir: &str, name: &str) -> Vec<String> {
    match dir {
        "" => root_keys(name),
        ROOT_DIR if matches!(name, ob_config::ROOT_CONFIG_FILE | "app-settings.json") => {
            // `state.rows` restyles the sidebar's groups
            vec!["settings".to_owned(), "sidebar".to_owned()]
        }
        ROOT_DIR if name == "repos.toml" => {
            vec!["settings".to_owned()]
        }
        "agent" | "context" if matches!(name, "@root.json" | "@root.turn.json") => {
            vec!["agent:@root".to_owned()]
        }
        "agent" => agent_keys(name),
        "decorators" => decorator_keys(name),
        "armada" if Path::new(name).extension() == Some("json".as_ref()) => {
            ["armadas", "sidebar", "worklist"]
                .map(str::to_owned)
                .to_vec()
        }
        "inbox" => agent_workspace(name).map_or_else(Vec::new, |ws| {
            vec!["sidebar".to_owned(), format!("inbox:{ws}")]
        }),
        "findings" => name.strip_suffix(".jsonl").map_or_else(Vec::new, |ws| {
            vec!["sidebar".to_owned(), format!("feedback:{ws}")]
        }),
        // unlike an agent file's, an outcome's workspace name may hold a dot
        "outcomes" => name
            .strip_suffix(".json")
            .filter(|ws| !ws.is_empty() && !ws.starts_with('.'))
            .map_or_else(Vec::new, |ws| {
                let mut keys = finished_keys(ws);
                keys.push("work-index".to_owned());

                keys
            }),
        "propose" => agent_workspace(name).map_or_else(Vec::new, proposal_keys),
        // what a workspace's step list is read from
        "phase" | "progress" => agent_workspace(name).map_or_else(Vec::new, |ws| {
            let mut keys = step_keys(ws);
            keys.push("prs:prs".to_owned());

            keys
        }),
        "history" | "automation" => log_keys(dir, name),
        "requests" | "proposals" if name.strip_suffix(".json").is_some() => {
            vec!["requests".to_owned(), "prs:prs".to_owned()]
        }
        "check-queue" if name == "order.state" || name.strip_suffix(".json").is_some() => {
            ["checks", "checks:queue", "prs:prs"]
                .map(str::to_owned)
                .to_vec()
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
        .flat_map(|ws| {
            [
                format!("agent:{ws}"),
                format!("top:{ws}"),
                format!("tasks:{ws}"),
            ]
        })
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
    let (meta, flag) = (meta.to_path_buf(), Arc::clone(&stop));

    if let Err(err) = std::thread::Builder::new()
        .name("obd-gui-watch".to_owned())
        .spawn(move || native::run(&meta, publish.as_ref(), &flag))
    {
        tracing::warn!("gui watch: could not start: {err}");
    }

    GuiWatch { stop }
}

/// The thread over `notify`'s native backend: inotify on Linux, `FSEvents` on macOS.
mod native {
    use std::collections::{BTreeMap, BTreeSet};
    use std::os::unix::fs::DirBuilderExt as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::time::Instant;

    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

    use notify::event::{CreateKind, ModifyKind, RemoveKind};
    use notify::{
        Config, Event, EventKind, EventKindMask, PathOp, RecommendedWatcher, Watcher as _,
    };

    use super::{KeyBatch, ROOT_DIR, STOP_CHECK, WATCHED_DIRS, artifact_watch, keys_in};

    /// How often a rescan looks again for folders that appeared while it added watches.
    const SETTLE: usize = 4;

    /// The most open files macOS gives a process by asking (`OPEN_MAX`).
    const OPEN_FILES: u64 = 10_240;

    /// The watcher and what each watched folder is for. Paths are canonical, as `FSEvents` reports them.
    pub(super) struct Watching {
        watcher: RecommendedWatcher,
        meta: PathBuf,
        dirs: BTreeMap<PathBuf, &'static str>,
        /// The trees watched recursively (macOS only).
        roots: BTreeSet<PathBuf>,
        /// The artifact folders as planned, and the same by canonical path.
        folders: artifact_watch::Folders,
        notes: artifact_watch::Folders,
        /// The artifact folders with a watch of their own (those in neither `dirs` nor `roots`).
        live: BTreeSet<PathBuf>,
        /// Folders that went, to unwatch with the next batch.
        gone: Vec<PathBuf>,
    }

    /// `notify` watches at most a twelfth of the open-file limit in `FSEvents` paths: 21 at the macOS
    /// default of 256, which the meta dir's folders alone use up.
    fn make_room_for_watches() {
        if !cfg!(target_os = "macos") {
            return;
        }
        let limit = getrlimit(Resource::Nofile);
        let room = limit.maximum.map_or(OPEN_FILES, |max| max.min(OPEN_FILES));
        if limit.current.is_none_or(|current| current >= room) {
            return;
        }
        let raised = Rlimit {
            current: Some(room),
            ..limit
        };
        if let Err(err) = setrlimit(Resource::Nofile, raised) {
            tracing::warn!("gui watch: cannot raise the open-file limit: {err}");
        }
    }

    fn canonical(path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
    }

    fn by_canonical_path(folders: &artifact_watch::Folders) -> artifact_watch::Folders {
        folders.iter().fold(
            artifact_watch::Folders::new(),
            |mut notes, (dir, watches)| {
                // two paths may name one folder
                notes
                    .entry(canonical(dir))
                    .or_default()
                    .extend(watches.iter().cloned());

                notes
            },
        )
    }

    /// Apply `ops` as one batch (`FSEvents` restarts its stream once a batch), going on past a
    /// failed one. Gives back the paths that failed.
    fn update(watcher: &mut RecommendedWatcher, mut ops: Vec<PathOp>) -> Vec<PathBuf> {
        let mut failed = Vec::new();

        while !ops.is_empty() {
            let Err(err) = watcher.update_paths(ops) else {
                break;
            };
            // unwatching a folder that is gone fails, and means nothing
            tracing::debug!("gui watch: cannot update a watch: {}", err.source);
            let Some(origin) = err.origin else {
                break;
            };
            failed.push(origin.as_path().to_path_buf());
            ops = err.remaining;
        }

        failed
    }

    /// `FSEvents` holds a folder handle for every parent of every stream path, and each handle slows
    /// every child process. A watch under a recursive one is no stream path, so these trees keep the
    /// handles few. inotify would instead watch every folder of every worktree.
    fn recursive_roots(meta: &Path) -> BTreeSet<PathBuf> {
        if !cfg!(target_os = "macos") {
            return BTreeSet::new();
        }

        meta.parent()
            .into_iter()
            .flat_map(ob_artifacts::artifact_roots)
            .filter(|root| root.is_dir())
            .map(|root| canonical(&root))
            .collect()
    }

    /// The watcher on the meta dir's folders. A folder that cannot be watched is skipped: the GUI polls its view.
    pub(super) fn open(
        meta: &Path,
        events: mpsc::Sender<notify::Result<Event>>,
    ) -> Option<Watching> {
        make_room_for_watches();
        // reads must send nothing, or a view's own read would publish it again
        let config = Config::default().with_event_kinds(EventKindMask::CORE);
        let watcher = RecommendedWatcher::new(events, config)
            .map_err(|err| tracing::warn!("gui watch: file events are not available: {err}"))
            .ok()?;
        let meta = canonical(meta);
        let mut dirs: BTreeMap<PathBuf, &'static str> = WATCHED_DIRS
            .into_iter()
            .filter_map(|dir| {
                let path = meta.join(dir);
                // holder sockets and ids are private
                let mode = if dir == "holders" { 0o700 } else { 0o777 };

                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(mode)
                    .create(&path)
                    .map_err(|err| {
                        tracing::warn!("gui watch: cannot watch {}: {err}", path.display());
                    })
                    .ok()
                    .map(|()| (canonical(&path), dir))
            })
            .collect();
        dirs.extend(meta.parent().map(|root| (root.to_path_buf(), ROOT_DIR)));
        let roots = recursive_roots(&meta);
        let mut watching = Watching {
            watcher,
            meta,
            dirs,
            roots,
            folders: artifact_watch::Folders::new(),
            notes: artifact_watch::Folders::new(),
            live: BTreeSet::new(),
            gone: Vec::new(),
        };
        // the roots go first, so no folder under one counts against the FSEvents path budget
        let folders = watching
            .dirs
            .keys()
            .filter(|path| !watching.roots.contains(*path))
            .map(PathOp::watch_non_recursive);
        let ops = watching
            .roots
            .iter()
            .map(PathOp::watch_recursive)
            .chain(folders)
            .collect();
        for path in update(&mut watching.watcher, ops) {
            tracing::warn!("gui watch: cannot watch {}", path.display());
        }

        Some(watching)
    }

    impl Watching {
        /// Watch the artifact folders as they are now.
        pub(super) fn follow(&mut self) {
            self.plan(self.planned());
            let _settled = (1..SETTLE).try_for_each(|_| self.step().then_some(()));
        }

        fn planned(&self) -> artifact_watch::Folders {
            self.meta.parent().map_or_default(artifact_watch::folders)
        }

        /// One more look at the folders; false when the watches already match them.
        fn step(&mut self) -> bool {
            let folders = self.planned();
            let changed = folders != self.folders;
            if changed {
                self.plan(folders);
            }

            changed
        }

        /// Move the watches to `folders`.
        fn plan(&mut self, folders: artifact_watch::Folders) {
            let notes = by_canonical_path(&folders);
            let wanted: BTreeSet<PathBuf> = notes
                .keys()
                // watching a root again would make it non-recursive
                .filter(|path| !self.dirs.contains_key(*path) && !self.roots.contains(*path))
                .cloned()
                .collect();
            // an inotify watch stays with a moved folder, so each is added again, which `notify`
            // turns into a watch on whatever the path names now; `FSEvents` watches paths
            let added = wanted
                .iter()
                .filter(|path| cfg!(target_os = "linux") || !self.live.contains(*path));
            let ops = std::mem::take(&mut self.gone)
                .into_iter()
                .map(PathOp::unwatch)
                .chain(self.live.difference(&wanted).map(PathOp::unwatch))
                .chain(added.map(PathOp::watch_non_recursive))
                .collect();
            let failed = update(&mut self.watcher, ops);
            for path in failed.iter().filter(|path| wanted.contains(*path)) {
                tracing::warn!("gui watch: cannot watch {}", path.display());
            }
            self.live = wanted
                .into_iter()
                .filter(|path| !failed.contains(path))
                .collect();
            self.folders = folders;
            self.notes = notes;
        }

        /// Stop following `path`, a folder that went and may be back under the same name; false
        /// when it was not followed.
        fn forget(&mut self, path: &Path, batch: &mut KeyBatch) -> bool {
            if !self.live.remove(path) {
                return false;
            }
            self.gone.push(path.to_path_buf());
            batch.add(self.artifact_keys(path), Instant::now());

            true
        }

        /// The keys of the artifact lists that read `path`.
        fn artifact_keys(&self, path: &Path) -> Vec<String> {
            self.notes
                .get(path)
                .into_iter()
                .flatten()
                .filter_map(|watch| match watch {
                    artifact_watch::Watch::Files(ws) => Some(artifact_watch::keys_of(ws)),
                    artifact_watch::Watch::Child(_) => None,
                })
                .flatten()
                .collect()
        }

        /// Hold the keys of every file there is: the backend dropped events and cannot say which.
        fn everything(&self, batch: &mut KeyBatch) {
            let files = self.dirs.iter().flat_map(|(path, dir)| {
                std::fs::read_dir(path)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .flat_map(|name| keys_in(&self.meta, dir, &name))
            });
            let artifacts = self.notes.keys().flat_map(|path| self.artifact_keys(path));
            batch.add(files.chain(artifacts).collect(), Instant::now());
        }

        /// Hold the keys of `events`, and follow the artifact folders again when they ask for it.
        pub(super) fn handle(
            &mut self,
            events: impl Iterator<Item = notify::Result<Event>>,
            batch: &mut KeyBatch,
        ) {
            let rescan = events
                .filter_map(|event| {
                    event
                        .map_err(|err| tracing::debug!("gui watch: {err}"))
                        .ok()
                })
                .fold(false, |rescan, event| self.take(&event, batch) | rescan);
            if rescan {
                let before = self.folders.clone();
                self.follow();
                let moved = artifact_watch::moved(&before, &self.folders);
                batch.add(moved, Instant::now());
            }
        }

        /// Hold the keys of a change to the entry `path`; true when the artifact folders to watch
        /// may have changed.
        fn entry(&self, path: &Path, folder: bool, batch: &mut KeyBatch) -> bool {
            let (Some(parent), Some(name)) = (
                path.parent(),
                path.file_name().and_then(|name| name.to_str()),
            ) else {
                return false;
            };
            let state = self.dirs.get(parent).is_some_and(|dir| {
                batch.add(keys_in(&self.meta, dir, name), Instant::now());

                dir.is_empty() && name == "state.json"
            });
            let noted = self.notes.get(parent).is_some_and(|watches| {
                let found = artifact_watch::outcome(watches, name, folder || path.is_dir());
                batch.add(found.keys, Instant::now());

                found.rescan
            });

            state || noted
        }

        /// Hold the keys of one change; true when the artifact folders to watch may have changed.
        fn take(&mut self, event: &Event, batch: &mut KeyBatch) -> bool {
            if event.kind.is_access() {
                return false;
            }
            let gone = matches!(
                event.kind,
                EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
            );
            let folder = matches!(
                event.kind,
                EventKind::Create(CreateKind::Folder) | EventKind::Remove(RemoveKind::Folder)
            );

            if event.need_rescan() {
                self.everything(batch);
            }

            event
                .paths
                .iter()
                .fold(event.need_rescan(), |rescan, path| {
                    let went = gone && self.forget(path, batch);
                    let found = self.entry(path, folder, batch);

                    rescan || went || found
                })
        }
    }

    pub(super) fn run(meta: &Path, publish: &(dyn Fn(&str) + Send + Sync), stop: &AtomicBool) {
        // unbounded: a bounded send that blocked would deadlock `unwatch`, which waits on the sending
        // thread, and one that dropped would leave views stale; this thread drains all of it each wake
        let (tx, rx) = mpsc::channel();
        let Some(mut watching) = open(meta, tx) else {
            return;
        };
        let mut batch = KeyBatch::default();
        watching.follow();

        while !stop.load(Ordering::Relaxed) {
            let wait = batch
                .wait(Instant::now())
                .map_or(STOP_CHECK, |left| left.min(STOP_CHECK));

            match rx.recv_timeout(wait) {
                Ok(first) => {
                    watching.handle(std::iter::once(first).chain(rx.try_iter()), &mut batch);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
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
        &["apps", "finished", "sidebar", "review", "prs:prs", "prs:reviews", "requests", "agent:@root", "departures", "repos", "settings", "labels", "work-index"]
    )]
    #[case("", "lineage.json", &["work-index"])]
    #[case("", "silenced.json", &["worklist", "prs:prs", "prs:reviews"])]
    #[case("", "mentions.json", &["worklist", "prs:prs", "prs:reviews"])]
    #[case("", "worklist-guesses.json", &["worklist"])]
    #[case("", "level-mapping.json", &["worklist"])]
    #[case("", "milestones.json", &["milestones"])]
    #[case("", "limits.json", &["sidebar"])]
    #[case("", "main-ci.json", &["sidebar", "repos", "settings"])]
    #[case("", "reclaim.json", &["sidebar"])]
    #[case("", "gui-focus.json", &["focus"])]
    #[case("", "gui-current.json", &[])]
    #[case("armada", "night.json", &["armadas", "sidebar", "worklist"])]
    #[case("armada", "night.lock", &[])]
    #[case("review-held", "ws1.json", &["prs:reviews", "held:ws1"])]
    #[case("review-held", "ws1.json.tmp", &[])]
    #[case("review-asks", "ws1.json", &["prs:reviews", "held:ws1"])]
    #[case("", "other.json", &[])]
    #[case("agent", "ws1.json", &["agent:ws1", "sidebar", "prs:prs"])]
    #[case("agent", "ws1.turn.json", &["agent:ws1", "sidebar", "prs:prs"])]
    #[case("agent", "ws1.launcher.json", &["settings"])]
    #[case("agent", "ws1.mcp", &["components"])]
    #[case("holders", "1a.ver", &["components"])]
    #[case("holders", "1a.spec", &[])]
    #[case("agent", "ws1.relaunch.json", &["agent:ws1"])]
    #[case("agent", "-bad.json", &[])]
    #[case("agent", "@root.json", &["agent:@root"])]
    #[case("agent", "@root.turn.json", &["agent:@root"])]
    #[case("context", "@root.json", &["agent:@root"])]
    #[case("context", "ws1.json", &[])]
    #[case("inbox", "ws1.json", &["sidebar", "inbox:ws1"])]
    #[case("inbox", "ws1.json.tmp", &[])]
    #[case("findings", "ws1.jsonl", &["sidebar", "feedback:ws1"])]
    #[case("findings", "ws1.lock", &[])]
    #[case("automation", "events.1.jsonl", &["automation"])]
    #[case("automation", "idle-open.json", &["automation"])]
    #[case("automation", "lock", &[])]
    #[case("outcomes", "ws1.json", &["finished", "finished:ws1", "labels", "work-index"])]
    #[case("outcomes", "app.v2.json", &["finished", "finished:app.v2", "labels", "work-index"])]
    #[case("propose", "ws1.json", &["proposals", "sidebar", "top:ws1"])]
    #[case("progress", "ws1.json", &["sidebar", "top:ws1", "prs:prs"])]
    #[case("phase", "ws1.json", &["sidebar", "top:ws1", "prs:prs"])]
    #[case("progress", "ws1.json.tmp", &[])]
    #[case("propose", "ws1.json.tmp", &[])]
    #[case("requests", "r1.json", &["requests", "prs:prs"])]
    #[case("proposals", "r1.json", &["requests", "prs:prs"])]
    #[case("proposals", "decide.lock", &[])]
    #[case("requests", "r1.tmp", &[])]
    #[case("check-queue", "000000000000001-2.json", &["checks", "checks:queue", "prs:prs"])]
    #[case("check-queue", "order.state", &["checks", "checks:queue", "prs:prs"])]
    #[case("check-queue", ".order.state.tmp", &[])]
    #[case("inbox", "ws1.json", &["sidebar", "inbox:ws1"])]
    #[case("decorators", "a.b.json", &["sidebar"])]
    #[case("decorators", "a.started.json", &[])]
    #[case("decorators", "a@tickets.json", &["worklist"])]
    #[case("decorators", "a@tickets.started.json", &[])]
    #[case("decorators", "a.refresh.json", &["worklist", "prs:prs", "prs:reviews"])]
    #[case("decorators", "a@prs.json", &["prs:prs", "prs:reviews"])]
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
    #[case("..", "config.yml", &["settings", "sidebar"])]
    #[case("..", "app-settings.json", &["settings", "sidebar"])]
    #[case("..", "repos.toml", &["settings"])]
    #[case("..", "state.json", &[])]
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
            ["agent:ws1", "sidebar", "prs:prs", "prs:reviews", "held:ws1"]
        );
        std::fs::write(dir.path().join("review-progress/review-a.b-1.json"), "{}").expect("write");
        assert_eq!(
            keys_in(dir.path(), "agent", "review-a.b-1.turn.json"),
            ["prs:reviews", "held:review-a.b-1"]
        );
        assert_eq!(
            keys_in(dir.path(), "agent", "ws2.json"),
            ["agent:ws2", "sidebar", "prs:prs"]
        );
        std::fs::create_dir_all(dir.path().join("agent")).expect("agent dir");
        std::fs::write(dir.path().join("agent/ws1.json"), "{}").expect("write");
        let state = keys_in(dir.path(), "", "state.json");
        assert!(state.contains(&"top:ws1".to_owned()), "{state:?}");
        assert!(state.contains(&"tasks:ws1".to_owned()), "{state:?}");
        assert!(state.contains(&"labels".to_owned()), "{state:?}");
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

    type Events = std::sync::mpsc::Receiver<notify::Result<notify::Event>>;

    /// The keys published up to and with `last`; panics when it does not come.
    fn keys_until(watching: &mut native::Watching, rx: &Events, last: &str) -> Vec<String> {
        let mut seen = Vec::new();

        for _ in 0..500 {
            if seen.iter().any(|key| key == last) {
                return seen;
            }
            let event = rx.recv_timeout(Duration::from_secs(5)).expect("an event");
            let mut batch = KeyBatch::default();
            watching.handle(std::iter::once(event), &mut batch);
            let later = Instant::now()
                .checked_add(Duration::from_secs(10))
                .expect("later");
            seen.extend(batch.take_due(later));
        }

        panic!("no {last} in 500 events: {seen:?}")
    }

    #[test]
    fn a_write_deep_under_a_watched_folder_publishes_nothing() {
        let root = tempfile::tempdir().expect("tempdir");
        let meta = root.path().join(".overbridge");
        std::fs::create_dir_all(meta.join("artifacts").join("w1")).expect("folder");
        std::fs::write(meta.join("state.json"), r#"{"workspaces":{"w1":{}}}"#).expect("state");
        let meta = meta.canonicalize().expect("meta");
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut watching = native::open(&meta, tx).expect("watcher");
        watching.follow();
        let mut batch = KeyBatch::default();

        // a recursive root reports these; only the parent folder says what a write means
        let deep = [
            "agent/old/ws1.json",
            "artifacts/w1/build/1~plan-a.md",
            "elsewhere/state.json",
        ]
        .map(|path| notify::Event::new(notify::EventKind::Any).add_path(meta.join(path)));
        watching.handle(deep.into_iter().map(Ok), &mut batch);

        assert_eq!(batch.wait(Instant::now()), None);
    }

    #[test]
    fn reading_a_watched_file_publishes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("limits.json");
        let sentinel = dir.path().join("unreleased.json");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watching = native::open(dir.path(), tx).expect("watcher");
        std::fs::write(&file, "{}").expect("write");
        // another key than the second sentinel's: a write sends several events
        std::fs::write(dir.path().join("releases.json"), "{}").expect("write");
        keys_until(&mut watching, &rx, "releases");

        std::fs::read_to_string(&file).expect("read");
        std::fs::write(&sentinel, "{}").expect("write");

        let seen = keys_until(&mut watching, &rx, "repos");
        assert!(!seen.contains(&"sidebar".to_owned()), "{seen:?}");
    }

    #[test]
    fn a_removed_and_recreated_artifact_folder_is_watched_again() {
        let root = tempfile::tempdir().expect("tempdir");
        let meta = root.path().join(".overbridge");
        let folder = meta.join("artifacts").join("w1");
        std::fs::create_dir_all(&folder).expect("folder");
        std::fs::write(meta.join("state.json"), r#"{"workspaces":{"w1":{}}}"#).expect("state");
        let (tx, rx) = std::sync::mpsc::channel();
        let mut watching = native::open(&meta, tx).expect("watcher");
        watching.follow();

        // back before the watch hears it went
        std::fs::remove_dir(&folder).expect("remove");
        std::fs::create_dir_all(&folder).expect("recreate");
        std::fs::write(meta.join("unreleased.json"), "{}").expect("write");
        keys_until(&mut watching, &rx, "repos");
        std::fs::write(folder.join("1~plan-a.md"), "# A").expect("write");

        keys_until(&mut watching, &rx, "artifacts:w1");
    }
}
