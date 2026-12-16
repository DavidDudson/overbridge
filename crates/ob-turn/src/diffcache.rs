//! Turn diffs never change: a turn's start and end are git trees, so the diff between them is fixed by those two ids.
//! The hook writes each turn's raw diff here when the turn stops and the viewer reads it back instead of running git.
//! Port of `src/turn-diff-cache.ts`; the file names are the same, so either side reads the other's.

use std::fmt::Write as _;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sha1::{Digest as _, Sha1};

/// Lines of context the cached diff holds.
pub const MIN_CONTEXT: u32 = 3;

/// A cached diff untouched this long is dropped: its turn has left the ring.
pub const CACHE_MAX_AGE: Duration = Duration::from_hours(3 * 24);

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
pub fn key_of(base: &str, target: &str, context: u32) -> String {
    let digest = Sha1::digest(format!("{base}\0{target}\0{context}").as_bytes());

    digest.iter().fold(String::with_capacity(40), |mut hex, b| {
        write!(hex, "{b:02x}").unwrap_or_default();
        hex
    })
}

fn file_of(meta: &Path, base: &str, target: &str, context: u32) -> PathBuf {
    turn_diff_dir(meta).join(format!("{}.diff", key_of(base, target, context)))
}

/// The cached diff of two trees at `context` lines; `None` when none is kept.
pub fn read_cached_diff(meta: &Path, base: &str, target: &str, context: u32) -> Option<String> {
    fs::read(file_of(meta, base, target, context))
        .ok()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Keep the diff of two trees; best effort, an atomic rename so a reader never sees half a file.
pub fn write_cached_diff(meta: &Path, base: &str, target: &str, context: u32, text: &str) {
    let file = file_of(meta, base, target, context);
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);

    let written = fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(turn_diff_dir(meta))
        .and_then(|()| {
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)
        })
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .and_then(|()| fs::rename(&tmp, &file));

    if written.is_err() {
        fs::remove_file(&tmp).unwrap_or_default();
    }
}

/// Drop every cached diff last written more than `max_age` before `now`.
pub fn prune_diff_cache(meta: &Path, now: SystemTime, max_age: Duration) {
    let Ok(entries) = fs::read_dir(turn_diff_dir(meta)) else {
        return;
    };

    for entry in entries.flatten() {
        let old = entry
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > max_age));

        if old {
            fs::remove_file(entry.path()).unwrap_or_default();
        }
    }
}
