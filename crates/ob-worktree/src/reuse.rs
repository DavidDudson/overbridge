//! A worktree diff read again only after the worktree changed.
//!
//! The change signal is drained on the calling thread before each read, so a write made before a read is never missed.
//! Where the signal cannot tell, the diff is read from git. Nothing that guards unsaved work may read through here.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ob_proto::gui::FileIndex;

use crate::runner::Git;
use crate::signal::Signal;

/// Repo diffs held, the most recently read first.
const HELD: usize = 32;

/// What one repo diff is read from, apart from the files and the index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Key {
    pub(crate) dir: PathBuf,
    pub(crate) revs: Vec<String>,
    /// The commit `HEAD` names: a soft reset moves it without touching a watched file.
    pub(crate) head: String,
    pub(crate) context: u32,
    /// The read also lists the staged files.
    pub(crate) indexed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Read {
    pub(crate) diff: String,
    pub(crate) index: Option<Vec<FileIndex>>,
}

type HeadReader = Box<dyn Fn(&Path) -> Option<String> + Send + Sync>;

pub(crate) struct Reuse {
    head_of: HeadReader,
    signal: Signal,
    held: Mutex<VecDeque<(Key, u64, Read)>>,
}

impl Reuse {
    pub(crate) fn new(head_of: impl Fn(&Path) -> Option<String> + Send + Sync + 'static) -> Self {
        Self {
            head_of: Box::new(head_of),
            signal: Signal::default(),
            held: Mutex::default(),
        }
    }

    pub(crate) fn head(&self, dir: &Path) -> Option<String> {
        (self.head_of)(dir)
    }

    /// The held read of `key` while its worktree is unchanged, else that of `read`, held when it says it is whole.
    pub(crate) fn read<E>(
        &self,
        git: &impl Git,
        key: Key,
        read: impl FnOnce() -> Result<(Read, bool), E>,
    ) -> Result<Read, E> {
        // Taken before the read, so a write during it misses next time.
        let stamp = self.signal.stamp(git, &key.dir);
        if let Some(found) = stamp.and_then(|stamp| self.held(&key, stamp)) {
            return Ok(found);
        }
        let (fresh, whole) = read()?;
        if whole && let Some(stamp) = stamp {
            self.keep(key, stamp, fresh.clone());
        }
        Ok(fresh)
    }

    fn held(&self, key: &Key, stamp: u64) -> Option<Read> {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let at = held
            .iter()
            .position(|(of, at, _)| of == key && *at == stamp)?;
        let entry = held.remove(at)?;
        let read = entry.2.clone();
        held.push_front(entry);
        drop(held);
        Some(read)
    }

    fn keep(&self, key: Key, stamp: u64, read: Read) {
        let mut held = self
            .held
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        held.retain(|(of, _, _)| *of != key);
        held.push_front((key, stamp, read));
        held.truncate(HELD);
        drop(held);
    }
}
