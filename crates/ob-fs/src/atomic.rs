//! Atomic whole-file writes and the locked read-modify-write of a JSON file (`withState`).

use std::error::Error;
use std::ffi::OsString;
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;
use serde::de::DeserializeOwned;
use thiserror::Error;

use crate::error::FsError;
use crate::lock::{LockPolicy, Pace, StateLock};

/// Writes made by this process so far, so every temp file name is its own.
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Why a locked update did not happen.
#[derive(Debug, Error)]
pub enum UpdateError<E> {
    /// The lock, the read or the write failed; the file is as it was.
    #[error(transparent)]
    Fs(FsError),
    /// The change closure refused; nothing was written.
    #[error(transparent)]
    Aborted(E),
}

/// `<path>.<n>.<pid>.tmp`: ends in `.<pid>.tmp` as `writeState`'s name does, so the temp reaper finds the writer's pid, and `<n>` counts writes in this process so two unlocked
/// writers of one path never share a temp file.
fn temp_path(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    let n = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{n}.{}.tmp", std::process::id()));
    PathBuf::from(name)
}

/// Write `bytes` to a temp file beside `path` and rename it over `path`, so a reader sees all or nothing.
///
/// A TypeScript reader never looks at temp files, so the extra counter in the name costs no compatibility.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), FsError> {
    let tmp = temp_path(path);
    fs::write(&tmp, bytes)
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|source| {
            drop(fs::remove_file(&tmp));
            FsError::Io {
                path: path.to_path_buf(),
                source,
            }
        })
}

/// Rename `from` to `to`, replacing a file at `to`; a folder moves whole when both are on one filesystem.
pub fn move_path(from: &Path, to: &Path) -> Result<(), FsError> {
    fs::rename(from, to).map_err(FsError::io(to))
}

/// [`write_atomic`] with the temp file created as `mode` (such as `0o600`), so the file never exists with wider bits.
pub fn write_atomic_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<(), FsError> {
    let tmp = temp_path(path);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)
        .and_then(|mut f| f.write_all(bytes))
        .and_then(|()| fs::rename(&tmp, path))
        .map_err(|source| {
            drop(fs::remove_file(&tmp));
            FsError::Io {
                path: path.to_path_buf(),
                source,
            }
        })
}

/// Read `path` as JSON: `None` when it does not exist, an error when it does not parse.
pub fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, FsError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|source| FsError::Json {
                path: path.to_path_buf(),
                source,
            }),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(FsError::io(path)(e)),
    }
}

/// Write `value` as `JSON.stringify(value, null, 2) + "\n"` would, atomically.
pub fn write_json<T: Serialize>(path: &Path, value: &T) -> Result<(), FsError> {
    let mut text = serde_json::to_string_pretty(value).map_err(|source| FsError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

/// Read `file`, change it, and write it back, all under the lock at `lock`.
///
/// A missing file starts from `fallback()`. A file that does not parse is an error and is left alone. When
/// `change` returns an error nothing is written.
pub fn update_json<T, R, E>(
    file: &Path,
    lock: &Path,
    policy: LockPolicy,
    pace: &impl Pace,
    fallback: impl FnOnce() -> T,
    change: impl FnOnce(&mut T) -> Result<R, E>,
) -> Result<R, UpdateError<E>>
where
    T: Serialize + DeserializeOwned,
    E: Error + 'static,
{
    let guard =
        StateLock::acquire(lock, policy, pace).map_err(|e| UpdateError::Fs(FsError::from(e)))?;
    let mut value = read_json(file)
        .map_err(UpdateError::Fs)?
        .unwrap_or_else(fallback);
    let out = change(&mut value).map_err(UpdateError::Aborted)?;
    write_json(file, &value).map_err(UpdateError::Fs)?;
    drop(guard);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::convert::Infallible;
    use std::io;

    use pretty_assertions::assert_eq;
    use serde_json::{Value, json};

    use super::*;
    use crate::lock::SystemPace;

    struct Files {
        _dir: tempfile::TempDir,
        file: PathBuf,
        lock: PathBuf,
    }

    fn files() -> Files {
        let dir = tempfile::tempdir().unwrap();
        Files {
            file: dir.path().join("state.json"),
            lock: dir.path().join("state.lock"),
            _dir: dir,
        }
    }

    fn bump(f: &Files, key: &str) -> Result<(), UpdateError<Infallible>> {
        update_json(
            &f.file,
            &f.lock,
            LockPolicy::default(),
            &SystemPace,
            || json!({"version": 1, "workspaces": {}}),
            |v: &mut Value| {
                v[key] = json!(1);
                Ok(())
            },
        )
    }

    #[test]
    fn a_missing_file_starts_from_the_fallback_and_is_written_like_json_stringify() {
        let f = files();
        bump(&f, "n").unwrap();
        assert_eq!(
            fs::read_to_string(&f.file).unwrap(),
            "{\n  \"version\": 1,\n  \"workspaces\": {},\n  \"n\": 1\n}\n"
        );
        assert!(!f.lock.exists(), "lock released");
        let left = fs::read_dir(f.file.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.path().extension().is_some_and(|x| x == "tmp"))
            .count();
        assert_eq!(left, 0, "temp files left");
    }

    #[test]
    fn key_order_of_an_existing_file_is_kept() {
        let f = files();
        fs::write(&f.file, "{\"z\":1,\"a\":2}").unwrap();
        bump(&f, "m").unwrap();
        assert_eq!(
            fs::read_to_string(&f.file).unwrap(),
            "{\n  \"z\": 1,\n  \"a\": 2,\n  \"m\": 1\n}\n"
        );
    }

    #[test]
    fn a_refused_change_writes_nothing_and_frees_the_lock() {
        let f = files();
        fs::write(&f.file, "{\"a\":1}").unwrap();
        let err = update_json(
            &f.file,
            &f.lock,
            LockPolicy::default(),
            &SystemPace,
            || json!({}),
            |_v: &mut Value| Err::<(), _>(io::Error::other("no")),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::Aborted(_)), "got {err:?}");
        assert_eq!(fs::read_to_string(&f.file).unwrap(), "{\"a\":1}");
        assert!(!f.lock.exists(), "lock released");
    }

    #[test]
    fn an_unparsable_file_is_an_error_and_is_never_overwritten() {
        let f = files();
        fs::write(&f.file, "{half").unwrap();
        let err = bump(&f, "n").unwrap_err();
        assert!(
            matches!(err, UpdateError::Fs(FsError::Json { .. })),
            "got {err:?}"
        );
        assert_eq!(fs::read_to_string(&f.file).unwrap(), "{half");
        assert!(!f.lock.exists(), "lock released");
    }

    #[test]
    fn a_private_write_is_0600_replaces_the_file_and_leaves_no_temp() {
        use std::os::unix::fs::PermissionsExt as _;
        let f = files();
        fs::write(&f.file, "old").unwrap();
        write_atomic_mode(&f.file, b"new\n", 0o600).unwrap();
        assert_eq!(fs::read_to_string(&f.file).unwrap(), "new\n");
        assert_eq!(
            fs::metadata(&f.file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let left = fs::read_dir(f.file.parent().unwrap()).unwrap().count();
        assert_eq!(left, 1, "only the file itself is left");
    }

    #[test]
    fn a_failed_private_write_is_an_io_error_naming_the_path() {
        let f = files();
        let missing = f.file.parent().unwrap().join("no/such/dir/x.json");
        let err = write_atomic_mode(&missing, b"x", 0o600).unwrap_err();
        assert!(
            matches!(&err, FsError::Io { path, .. } if *path == missing),
            "got {err:?}"
        );
    }

    #[test]
    fn read_json_tells_missing_from_present() {
        let f = files();
        assert_eq!(read_json::<Value>(&f.file).unwrap(), None);
        write_json(&f.file, &json!([1, 2])).unwrap();
        assert_eq!(read_json::<Value>(&f.file).unwrap(), Some(json!([1, 2])));
    }
}
