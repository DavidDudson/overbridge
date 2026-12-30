//! Folder watches on a worktree and its git dirs, read without blocking when a stamp is asked for.

use std::collections::{BTreeSet, VecDeque};
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use rustix::fs::inotify::{CreateFlags, ReadFlags, Reader, WatchFlags, add_watch, init};

use crate::runner::Git;

/// Worktrees watched at once, the most recently asked first.
const TREES: usize = 16;

/// Folders watched per worktree; a larger one has no signal.
const FOLDERS: usize = 20_000;

/// The files of a worktree's git dir that change what a diff shows.
const GIT_FILES: [&str; 3] = ["index", "HEAD", "config.worktree"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Worktree,
    /// Only [`GIT_FILES`] count.
    GitDir,
    /// The shared git dir: its `config`.
    Common,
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
    root: PathBuf,
    events: OwnedFd,
    folders: std::collections::HashMap<i32, Folder>,
    stamp: u64,
}

#[derive(Debug, Default)]
pub struct Signal {
    trees: Mutex<VecDeque<Tree>>,
    stamps: AtomicU64,
}

impl Signal {
    /// A number that stays the same while nothing in `worktree` changed. The first call watches it. `None` when it
    /// cannot be watched whole, so the caller must read it.
    pub fn stamp(&self, git: &impl Git, worktree: &Path) -> Option<u64> {
        if let Some(stamp) = self.watched(worktree) {
            return Some(stamp);
        }
        // Armed outside the lock: it runs git, and another worktree's read need not wait.
        let tree = self.arm(git, worktree)?;
        let stamp = tree.stamp;
        let mut trees = self.trees();
        trees.retain(|held| held.root != worktree);
        trees.push_front(tree);
        trees.truncate(TREES);
        drop(trees);
        Some(stamp)
    }

    /// Folders watched now.
    #[must_use]
    pub fn watches(&self) -> usize {
        self.trees().iter().map(|tree| tree.folders.len()).sum()
    }

    fn trees(&self) -> MutexGuard<'_, VecDeque<Tree>> {
        self.trees
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn next(&self) -> u64 {
        self.stamps.fetch_add(1, Ordering::Relaxed)
    }

    fn watched(&self, worktree: &Path) -> Option<u64> {
        let mut trees = self.trees();
        let at = trees.iter().position(|tree| tree.root == worktree)?;
        let mut tree = trees.remove(at)?;
        match drain(&tree) {
            Seen::Quiet => {}
            Seen::Changed => tree.stamp = self.next(),
            Seen::Stale => return None,
        }
        let stamp = tree.stamp;
        trees.push_front(tree);
        drop(trees);
        Some(stamp)
    }

    fn arm(&self, git: &impl Git, root: &Path) -> Option<Tree> {
        // A change inside a submodule shows in the diff, and its folders are another repo's.
        if root.join(".gitmodules").exists() {
            return None;
        }
        let events = init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC).ok()?;
        let mut tree = Tree {
            root: root.to_path_buf(),
            events,
            folders: std::collections::HashMap::new(),
            stamp: self.next(),
        };
        let git_dir = ob_fs::git_index_path(root)?.parent()?.to_path_buf();
        let common = std::fs::read_to_string(git_dir.join("commondir"))
            .map_or_else(|_| git_dir.clone(), |named| git_dir.join(named.trim_end()));
        watch(&mut tree, &git_dir, Folder::GitDir)?;
        if common != git_dir {
            watch(&mut tree, &common, Folder::Common)?;
        }
        if common.join("info").is_dir() {
            watch(&mut tree, &common.join("info"), Folder::Info)?;
        }
        let walked = walk(&mut tree, git, root)?;
        // A tracked file may sit in an ignored folder.
        let tracked = git.run(root, &["ls-files", "-z"], "").ok()?;
        let extra: BTreeSet<PathBuf> = tracked
            .split_terminator('\0')
            .flat_map(|file| Path::new(file).ancestors().skip(1))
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
    if events.contains(ReadFlags::QUEUE_OVERFLOW) {
        return Seen::Stale;
    }
    let Some(folder) = folder else {
        return Seen::Stale;
    };
    let named = |wanted: &[&str]| name.is_some_and(|name| wanted.contains(&name));
    match folder {
        Folder::GitDir if named(&GIT_FILES) => Seen::Changed,
        Folder::Common if named(&["config"]) => Seen::Changed,
        Folder::GitDir | Folder::Common => Seen::Quiet,
        Folder::Info => Seen::Stale,
        Folder::Worktree => {
            let appeared = events.intersects(ReadFlags::CREATE | ReadFlags::MOVED_TO)
                && events.contains(ReadFlags::ISDIR);
            if appeared || named(&[".gitignore", ".gitmodules"]) {
                Seen::Stale
            } else {
                Seen::Changed
            }
        }
    }
}
