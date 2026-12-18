//! The mtime cache: re-read and re-parse a file only when its stamp changed (`cachedRead` in `src/gauge.ts`).

use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

/// What identifies one version of a file: modification time (ns), inode and size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    mtime_sec: i64,
    mtime_nsec: i64,
    inode: u64,
    size: u64,
}

impl Stamp {
    /// The stamp of `path`, or `None` when it cannot be read.
    #[must_use]
    pub fn of(path: &Path) -> Option<Self> {
        fs::metadata(path).ok().map(|meta| Self {
            mtime_sec: meta.mtime(),
            mtime_nsec: meta.mtime_nsec(),
            inode: meta.ino(),
            size: meta.size(),
        })
    }
}

struct Entry<T> {
    stamp: Stamp,
    value: Option<T>,
}

/// A cache of one parser's results by path. A file that is missing or does not parse reads as `None`.
pub struct ReadCache<T, P> {
    parse: P,
    entries: HashMap<PathBuf, Entry<T>>,
}

impl<T, P: Fn(&str) -> Option<T>> ReadCache<T, P> {
    /// An empty cache that turns file text into `T` with `parse`.
    pub fn new(parse: P) -> Self {
        Self {
            parse,
            entries: HashMap::new(),
        }
    }

    /// The parsed file, re-read only when its stamp differs from the cached one.
    pub fn read(&mut self, path: &Path) -> Option<&T> {
        let Some(stamp) = Stamp::of(path) else {
            self.entries.remove(path);
            return None;
        };
        let fresh = self
            .entries
            .get(path)
            .is_some_and(|entry| entry.stamp == stamp);
        if !fresh {
            let value = fs::read_to_string(path)
                .ok()
                .and_then(|text| (self.parse)(&text));
            self.entries
                .insert(path.to_path_buf(), Entry { stamp, value });
        }
        self.entries
            .get(path)
            .and_then(|entry| entry.value.as_ref())
    }
}

impl<T, P> fmt::Debug for ReadCache<T, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReadCache")
            .field("entries", &self.entries.len())
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use pretty_assertions::assert_eq;

    use super::*;

    fn number(text: &str) -> Option<u32> {
        text.trim().parse().ok()
    }

    #[test]
    fn an_unchanged_file_is_parsed_once() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f");
        fs::write(&path, "7").unwrap();
        let parses = Cell::new(0_u32);
        let mut cache = ReadCache::new(|text: &str| {
            parses.set(parses.get() + 1);
            number(text)
        });
        assert_eq!(cache.read(&path), Some(&7));
        assert_eq!(cache.read(&path), Some(&7));
        assert_eq!(parses.get(), 1, "parses after two reads");
    }

    #[test]
    fn a_changed_file_is_parsed_again() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f");
        fs::write(&path, "7").unwrap();
        let mut cache = ReadCache::new(number);
        assert_eq!(cache.read(&path), Some(&7));
        fs::write(&path, "1234").unwrap();
        assert_eq!(cache.read(&path), Some(&1234));
    }

    #[test]
    fn a_missing_file_is_none_and_a_bad_one_is_none_without_reparsing() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("f");
        let parses = Cell::new(0_u32);
        let mut cache = ReadCache::new(|text: &str| {
            parses.set(parses.get() + 1);
            number(text)
        });
        assert_eq!(cache.read(&path), None);
        fs::write(&path, "nope").unwrap();
        assert_eq!(cache.read(&path), None);
        assert_eq!(cache.read(&path), None);
        assert_eq!(parses.get(), 1, "a parse failure is cached");
        fs::remove_file(&path).unwrap();
        assert_eq!(cache.read(&path), None);
    }
}
