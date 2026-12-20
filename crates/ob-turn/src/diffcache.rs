//! Cached turn diffs, which never change.
//!
//! A turn's start and end are git trees, so the diff between them is fixed by those two ids.
//! The hook writes each turn's raw diff here when the turn stops and the viewer reads it back instead of running git.

use std::fmt::Write as _;
use std::fs;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha1::{Digest as _, Sha1};

/// Lines of context the cached diff holds.
pub const MIN_CONTEXT: u32 = 3;

/// A cached diff untouched this long is dropped: its turn has left the ring.
pub const CACHE_MAX_AGE: Duration = Duration::from_hours(3 * 24);

#[must_use]
pub fn turn_diff_dir(meta: &Path) -> PathBuf {
    meta.join("turn-diff")
}

/// The `git diff` arguments every focused view is built from, shared so a precomputed diff is the one the viewer would have read.
pub fn focused_diff_args(context: u32, base: &str, target: Option<&str>) -> Vec<String> {
    let mut args: Vec<String> = [
        "-c",
        "core.quotepath=off",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
        "--no-color",
        "--src-prefix=a/",
        "--dst-prefix=b/",
        "--submodule=short",
        "--ignore-submodules=none",
        "-M",
    ]
    .map(str::to_owned)
    .to_vec();

    args.push(format!("-U{context}"));
    args.push(base.to_owned());
    args.extend(target.map(str::to_owned));
    args.push("--".to_owned());

    args
}

/// The cache key: sha1 of `base NUL target NUL context`, in hex.
#[must_use]
pub fn key_of(base: &str, target: &str, context: u32) -> String {
    let digest = Sha1::digest(format!("{base}\0{target}\0{context}").as_bytes());

    digest
        .iter()
        .fold(String::with_capacity(40), |mut hex, byte| {
            write!(hex, "{byte:02x}").unwrap_or_default();
            hex
        })
}

fn file_of(meta: &Path, base: &str, target: &str, context: u32) -> PathBuf {
    turn_diff_dir(meta).join(format!("{}.diff", key_of(base, target, context)))
}

/// The cached diff of two trees at `context` lines; `None` when none is kept.
#[must_use]
pub fn read_cached_diff(meta: &Path, base: &str, target: &str, context: u32) -> Option<String> {
    fs::read(file_of(meta, base, target, context))
        .ok()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// Keep the diff of two trees; best effort, an atomic rename so a reader never sees half a file.
pub fn write_cached_diff(meta: &Path, base: &str, target: &str, context: u32, text: &str) {
    let file = file_of(meta, base, target, context);
    let dir = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(turn_diff_dir(meta));
    let _written = dir.is_ok() && ob_fs::write_atomic_mode(&file, text.as_bytes(), 0o600).is_ok();
}

/// Drop every cached diff last written more than `max_age` before `now`.
pub fn prune_diff_cache(meta: &Path, now: SystemTime, max_age: Duration) {
    let Ok(entries) = fs::read_dir(turn_diff_dir(meta)) else {
        return;
    };

    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| now.duration_since(modified).is_ok_and(|age| age > max_age));

        if old {
            fs::remove_file(entry.path()).unwrap_or_default();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_diff_reads_back_for_its_two_trees_and_nothing_else() {
        let meta = tempfile::tempdir().expect("meta dir");

        write_cached_diff(meta.path(), "a", "b", 3, "diff text\n");

        assert_eq!(
            read_cached_diff(meta.path(), "a", "b", 3).as_deref(),
            Some("diff text\n")
        );
        assert_eq!(read_cached_diff(meta.path(), "a", "b", 5), None);
        assert_eq!(read_cached_diff(meta.path(), "b", "a", 3), None);
    }

    #[test]
    fn pruning_drops_old_entries_and_keeps_new_ones() {
        let meta = tempfile::tempdir().expect("meta dir");
        let max_age = Duration::from_secs(60);

        write_cached_diff(meta.path(), "a", "b", 3, "x");
        prune_diff_cache(
            meta.path(),
            SystemTime::now() + Duration::from_secs(1),
            max_age,
        );
        assert_eq!(
            read_cached_diff(meta.path(), "a", "b", 3).as_deref(),
            Some("x")
        );

        prune_diff_cache(
            meta.path(),
            SystemTime::now() + Duration::from_secs(120),
            max_age,
        );
        assert_eq!(read_cached_diff(meta.path(), "a", "b", 3), None);
    }

    #[test]
    fn the_diff_args_end_with_the_context_and_both_trees() {
        let args = focused_diff_args(3, "a", Some("b"));

        assert_eq!(args[args.len() - 4..], ["-U3", "a", "b", "--"]);
        assert!(focused_diff_args(3, "a", None).contains(&"--no-ext-diff".to_owned()));
    }
}
