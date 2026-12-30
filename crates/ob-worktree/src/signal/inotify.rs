//! Folder watches on a worktree and its git dirs, read without blocking when a stamp is asked for.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rustix::fs::inotify::{CreateFlags, ReadFlags, Reader, WatchFlags, add_watch, init};

use super::outside::Outside;
use crate::runner::Git;

/// Worktrees watched at once, the most recently asked first.
const TREES: usize = 16;

/// Folders watched per worktree; a larger one has no signal. All of [`TREES`] stay within a quarter of the usual
/// `max_user_watches`.
const FOLDERS: usize = 8_192;

/// How long a worktree that could not be watched is read from git without trying again.
const REFUSED: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Worktree,
    /// Only the index and `HEAD` count.
    GitDir,
    /// `info/`: excludes and attributes.
    Info,
}

/// What the queued events say, the worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Seen {
    Quiet,
    Changed,
    /// The folders to watch may have changed.
    Stale,
}

#[derive(Debug)]
struct Tree {
    events: OwnedFd,
    folders: HashMap<i32, Folder>,
    /// The git files outside the watched folders.
    outside: Outside,
    stamp: u64,
    lost: bool,
}

/// A watched worktree, locked apart from the list so one worktree's events never hold up another.
type Held = (PathBuf, Arc<Mutex<Tree>>);

#[derive(Debug, Default)]
pub struct Signal {
    trees: Mutex<VecDeque<Held>>,
    refused: Mutex<Vec<(PathBuf, Instant)>>,
    stamps: AtomicU64,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Signal {
    /// A number that stays the same while nothing in `worktree` changed. The first call watches it. `None` when it
    /// cannot be watched whole, so the caller must read it.
    pub fn stamp(&self, git: &impl Git, worktree: &Path) -> Option<u64> {
        if let Some(stamp) = self.watched(worktree) {
            return Some(stamp);
        }
        if self.is_refused(worktree) {
            return None;
        }
        // Armed outside the lock: it runs git, and another worktree's read need not wait.
        let Some(tree) = self.arm(git, worktree) else {
            // A lost tree has no events left to say so, and its stamp must not be given again.
            self.drop_tree(worktree);
            locked(&self.refused).push((worktree.to_path_buf(), Instant::now()));
            return None;
        };
        let stamp = tree.stamp;
        self.hold((worktree.to_path_buf(), Arc::new(Mutex::new(tree))));
        Some(stamp)
    }

    fn drop_tree(&self, worktree: &Path) {
        let mut trees = locked(&self.trees);
        let (gone, kept): (VecDeque<Held>, VecDeque<Held>) =
            trees.drain(..).partition(|(root, _)| root == worktree);
        *trees = kept;
        drop(trees);
        drop(gone);
    }

    /// Folders watched now.
    #[must_use]
    pub fn watches(&self) -> usize {
        let held: Vec<_> = locked(&self.trees)
            .iter()
            .map(|(_, tree)| Arc::clone(tree))
            .collect();
        held.iter().map(|tree| locked(tree).folders.len()).sum()
    }

    fn next(&self) -> u64 {
        self.stamps.fetch_add(1, Ordering::Relaxed)
    }

    fn is_refused(&self, worktree: &Path) -> bool {
        let mut refused = locked(&self.refused);
        refused.retain(|(_, at)| at.elapsed() < REFUSED);
        refused.iter().any(|(root, _)| root == worktree)
    }

    /// Put `held` first. What it pushes out is closed after the lock is let go.
    fn hold(&self, held: Held) {
        let mut trees = locked(&self.trees);
        let (same, mut kept): (VecDeque<Held>, VecDeque<Held>) =
            trees.drain(..).partition(|(root, _)| *root == held.0);
        kept.push_front(held);
        let evicted = kept.split_off(kept.len().min(TREES));
        *trees = kept;
        drop(trees);
        drop((same, evicted));
    }

    fn watched(&self, worktree: &Path) -> Option<u64> {
        let tree = locked(&self.trees)
            .iter()
            .find(|(root, _)| root == worktree)
            .map(|(_, tree)| Arc::clone(tree))?;
        let mut watched = locked(&tree);
        let seen = if watched.lost || watched.outside.moved() {
            Seen::Stale
        } else {
            drain(&watched)
        };
        match seen {
            Seen::Quiet => {}
            Seen::Changed => watched.stamp = self.next(),
            Seen::Stale => {
                // for another reader of this tree, who would find the queue empty
                watched.lost = true;
                return None;
            }
        }
        let stamp = watched.stamp;
        drop(watched);
        self.hold((worktree.to_path_buf(), tree));
        Some(stamp)
    }

    fn arm(&self, git: &impl Git, root: &Path) -> Option<Tree> {
        // A change inside a submodule shows in the diff, and its folders are another repo's.
        let listed = git.run(root, &["ls-files", "-z", "--stage"], "").ok()?;
        let tracked: Vec<(&str, &str)> = listed
            .split_terminator('\0')
            .map(|entry| entry.split_once('\t'))
            .collect::<Option<_>>()?;
        if tracked.iter().any(|(mode, _)| mode.starts_with("160000")) {
            return None;
        }
        let events = init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()?;
        let git_dir = ob_fs::git_index_path(root)?.parent()?.to_path_buf();
        let common = std::fs::read_to_string(git_dir.join("commondir"))
            .map_or_else(|_| git_dir.clone(), |named| git_dir.join(named.trim_end()));
        let mut tree = Tree {
            events,
            folders: HashMap::new(),
            outside: Outside::read(git, root)?,
            stamp: self.next(),
            lost: false,
        };
        watch(&mut tree, &git_dir, Folder::GitDir)?;
        if common.join("info").is_dir() {
            watch(&mut tree, &common.join("info"), Folder::Info)?;
        }
        let walked = walk(&mut tree, git, root)?;
        // A tracked file may sit in an ignored folder.
        let extra: BTreeSet<PathBuf> = tracked
            .iter()
            .flat_map(|(_, file)| Path::new(file).ancestors().skip(1))
            .map(|folder| root.join(folder))
            .filter(|folder| !walked.contains(folder) && folder.is_dir())
            .collect();
        for folder in extra {
            watch(&mut tree, &folder, Folder::Worktree)?;
        }
        Some(tree)
    }
}

/// Watch every folder git does not ignore, a level at a time. Each is watched before it is listed, so a folder made
/// after the listing raises an event.
fn walk(tree: &mut Tree, git: &impl Git, root: &Path) -> Option<BTreeSet<PathBuf>> {
    let mut walked = BTreeSet::new();
    let mut level = vec![root.to_path_buf()];
    while !level.is_empty() {
        let mut below = String::new();
        for folder in level {
            watch(tree, &folder, Folder::Worktree)?;
            for child in subfolders(&folder)? {
                below.push_str(child.strip_prefix(root).ok()?.to_str()?);
                below.push_str("/\0");
            }
            walked.insert(folder);
        }
        if below.is_empty() {
            break;
        }
        let ignored = git.ignored(root, &below).ok()?;
        let ignored: BTreeSet<&str> = ignored.split_terminator('\0').collect();
        level = below
            .split_terminator('\0')
            .filter(|folder| !ignored.contains(folder))
            .map(|folder| root.join(folder))
            .collect();
    }
    Some(walked)
}

/// The folders directly in `folder`, without the git dir and repos inside this one, which show no lines.
fn subfolders(folder: &Path) -> Option<Vec<PathBuf>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).ok()? {
        let entry = entry.ok()?;
        let repo = entry.file_name() == ".git" || entry.path().join(".git").exists();
        if entry.file_type().ok()?.is_dir() && !repo {
            found.push(entry.path());
        }
    }
    Some(found)
}

fn watch(tree: &mut Tree, folder: &Path, kind: Folder) -> Option<()> {
    if tree.folders.len() >= FOLDERS {
        return None;
    }
    let mask = WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MODIFY
        | WatchFlags::ATTRIB
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF
        | WatchFlags::ONLYDIR;
    let id = add_watch(&tree.events, folder, mask).ok()?;
    tree.folders.insert(id, kind);
    Some(())
}

/// Read every queued event; the kernel queues one before the write that raised it returns.
fn drain(tree: &Tree) -> Seen {
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut reader = Reader::new(&tree.events, &mut buffer);
    let mut seen = Seen::Quiet;
    loop {
        match reader.next() {
            Ok(event) => {
                let name = event.file_name().and_then(|name| name.to_str().ok());
                seen = seen.max(judge(
                    tree.folders.get(&event.wd()).copied(),
                    event.events(),
                    name,
                ));
            }
            Err(rustix::io::Errno::WOULDBLOCK) => return seen,
            Err(_) => return Seen::Stale,
        }
    }
}

fn judge(folder: Option<Folder>, events: ReadFlags, name: Option<&str>) -> Seen {
    let lost = ReadFlags::QUEUE_OVERFLOW
        | ReadFlags::DELETE_SELF
        | ReadFlags::MOVE_SELF
        | ReadFlags::UNMOUNT
        | ReadFlags::IGNORED;
    if events.intersects(lost) {
        return Seen::Stale;
    }
    let Some(folder) = folder else {
        return Seen::Stale;
    };
    let named = |wanted: &[&str]| name.is_some_and(|name| wanted.contains(&name));
    match folder {
        // the index may now track a file in a folder that is not watched
        Folder::GitDir if named(&["index", "config.worktree"]) => Seen::Stale,
        Folder::GitDir if named(&["HEAD"]) => Seen::Changed,
        Folder::GitDir => Seen::Quiet,
        Folder::Info => Seen::Stale,
        Folder::Worktree => {
            let appeared = events.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO)
                && events.contains(ReadFlags::ISDIR);
            if appeared || named(&[".gitignore"]) {
                Seen::Stale
            } else {
                Seen::Changed
            }
        }
    }
}
