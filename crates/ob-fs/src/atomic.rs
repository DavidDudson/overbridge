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
pub enum UpdateError<Failure> {
    /// The lock, the read or the write failed; the file is as it was.
    #[error(transparent)]
    Fs(FsError),
    /// The change closure refused; nothing was written.
    #[error(transparent)]
    Aborted(Failure),
}

/// `<path>.<n>.<pid>.tmp`: ends in `.<pid>.tmp` as `writeState`'s name does, so the temp reaper finds the writer's pid, and `<n>` counts writes in this process so two unlocked
/// writers of one path never share a temp file.
fn temp_path(path: &Path) -> PathBuf {
    let mut name: OsString = path.as_os_str().to_owned();
    let num = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".{num}.{}.tmp", std::process::id()));
    PathBuf::from(name)
}

/// Write `bytes` to a temp file beside `path` and rename it over `path`, so a reader sees all or nothing.
///
/// A TypeScript reader never looks at temp files, so the extra counter in the name costs no compatibility.
///
/// # Errors
///
/// [`FsError::Io`] when the temp file cannot be written or renamed; the temp file is then removed.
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
///
/// # Errors
///
/// [`FsError::Io`] when the rename fails.
pub fn move_path(from: &Path, to: &Path) -> Result<(), FsError> {
    fs::rename(from, to).map_err(FsError::io(to))
}

/// [`write_atomic`] with the temp file created as `mode` (such as `0o600`), so the file never exists with wider bits.
///
/// # Errors
///
/// [`FsError::Io`] when the temp file already exists or cannot be created, written or renamed; the temp file is then removed.
pub fn write_atomic_mode(path: &Path, bytes: &[u8], mode: u32) -> Result<(), FsError> {
    let tmp = temp_path(path);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&tmp)
        .and_then(|mut func| func.write_all(bytes))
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
///
/// # Errors
///
/// [`FsError::Json`] when the file is not valid JSON for `Item`; [`FsError::Io`] when it cannot be read for any reason but being absent.
pub fn read_json<Item: DeserializeOwned>(path: &Path) -> Result<Option<Item>, FsError> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|source| FsError::Json {
                path: path.to_path_buf(),
                source,
            }),
        Err(entry) if entry.kind() == ErrorKind::NotFound => Ok(None),
        Err(entry) => Err(FsError::io(path)(entry)),
    }
}

/// Write `value` as `JSON.stringify(value, null, 2) + "\n"` would, atomically.
///
/// # Errors
///
/// [`FsError::Json`] when `value` cannot be serialized; otherwise the errors of [`write_atomic`].
pub fn write_json<Item: Serialize>(path: &Path, value: &Item) -> Result<(), FsError> {
    let mut text = serde_json::to_string_pretty(value).map_err(|source| FsError::Json {
        path: path.to_path_buf(),
        source,
    })?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

/// Read `file`, change it, and write it back, all under the lock at `locking.0`, taken with the policy `locking.1`.
///
/// A missing file starts from `fallback()`. A file that does not parse is an error and is left alone. When
/// `change` returns an error nothing is written.
///
/// # Errors
///
/// [`UpdateError`] when the lock cannot be taken, the file cannot be read or parsed, `change` fails, or the result cannot be written.
pub fn update_json<Item, Output, Failure>(
    file: &Path,
    locking: (&Path, LockPolicy),
    pace: &impl Pace,
    fallback: impl FnOnce() -> Item,
    change: impl FnOnce(&mut Item) -> Result<Output, Failure>,
) -> Result<Output, UpdateError<Failure>>
where
    Item: Serialize + DeserializeOwned,
    Failure: Error + 'static,
{
    update_json_then(file, locking, pace, fallback, (change, |_: &Output| ()))
}

/// [`update_json`] with `(change, written)`: `written` runs under the same lock once the file holds the change.
///
/// # Errors
///
/// As [`update_json`]; `written` is not called on any of them.
pub fn update_json_then<Item, Output, Failure>(
    file: &Path,
    locking: (&Path, LockPolicy),
    pace: &impl Pace,
    fallback: impl FnOnce() -> Item,
    (change, written): (
        impl FnOnce(&mut Item) -> Result<Output, Failure>,
        impl FnOnce(&Output),
    ),
) -> Result<Output, UpdateError<Failure>>
where
    Item: Serialize + DeserializeOwned,
    Failure: Error + 'static,
{
    let (lock, policy) = locking;
    let guard = StateLock::acquire(lock, policy, pace)
        .map_err(|entry| UpdateError::Fs(FsError::from(entry)))?;
    let mut value = read_json(file)
        .map_err(UpdateError::Fs)?
        .unwrap_or_else(fallback);
    let out = change(&mut value).map_err(UpdateError::Aborted)?;
    write_json(file, &value).map_err(UpdateError::Fs)?;
    written(&out);
    drop(guard);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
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

    #[test]
    fn the_follow_up_runs_only_once_the_file_is_written() {
        let func = files();
        let cases = [((1, 1), false), ((0, 0), true)];

        for (key, written) in cases {
            let mut ran = false;
            let done = update_json_then(
                &func.file,
                (&func.lock, LockPolicy::default()),
                &SystemPace,
                BTreeMap::<(u8, u8), u8>::new,
                (
                    |map: &mut BTreeMap<(u8, u8), u8>| {
                        map.extend((key != (0, 0)).then_some((key, 1)));
                        Ok::<_, Infallible>(())
                    },
                    |(): &()| ran = true,
                ),
            );

            assert_eq!((done.is_ok(), ran), (written, written));
        }
    }

    fn bump(func: &Files, key: &str) -> Result<(), UpdateError<Infallible>> {
        update_json(
            &func.file,
            (&func.lock, LockPolicy::default()),
            &SystemPace,
            || json!({"version": 1, "workspaces": {}}),
            |val: &mut Value| {
                val[key] = json!(1);
                Ok(())
            },
        )
    }

    #[test]
    fn a_missing_file_starts_from_the_fallback_and_is_written_like_json_stringify() {
        let func = files();
        bump(&func, "n").unwrap();
        assert_eq!(
            fs::read_to_string(&func.file).unwrap(),
            "{\n  \"version\": 1,\n  \"workspaces\": {},\n  \"n\": 1\n}\n"
        );
        assert!(!func.lock.exists(), "lock released");
        let left = fs::read_dir(func.file.parent().unwrap())
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().is_some_and(|item| item == "tmp"))
            .count();
        assert_eq!(left, 0, "temp files left");
    }

    #[test]
    fn key_order_of_an_existing_file_is_kept() {
        let func = files();
        fs::write(&func.file, "{\"z\":1,\"a\":2}").unwrap();
        bump(&func, "m").unwrap();
        assert_eq!(
            fs::read_to_string(&func.file).unwrap(),
            "{\n  \"z\": 1,\n  \"a\": 2,\n  \"m\": 1\n}\n"
        );
    }

    #[test]
    fn a_refused_change_writes_nothing_and_frees_the_lock() {
        let func = files();
        fs::write(&func.file, "{\"a\":1}").unwrap();
        let err = update_json(
            &func.file,
            (&func.lock, LockPolicy::default()),
            &SystemPace,
            || json!({}),
            |_v: &mut Value| Err::<(), _>(io::Error::other("no")),
        )
        .unwrap_err();
        assert!(matches!(err, UpdateError::Aborted(_)), "got {err:?}");
        assert_eq!(fs::read_to_string(&func.file).unwrap(), "{\"a\":1}");
        assert!(!func.lock.exists(), "lock released");
    }

    #[test]
    fn an_unparsable_file_is_an_error_and_is_never_overwritten() {
        let func = files();
        fs::write(&func.file, "{half").unwrap();
        let err = bump(&func, "n").unwrap_err();
        assert!(
            matches!(err, UpdateError::Fs(FsError::Json { .. })),
            "got {err:?}"
        );
        assert_eq!(fs::read_to_string(&func.file).unwrap(), "{half");
        assert!(!func.lock.exists(), "lock released");
    }

    #[test]
    fn a_private_write_is_0600_replaces_the_file_and_leaves_no_temp() {
        use std::os::unix::fs::PermissionsExt as _;
        let func = files();
        fs::write(&func.file, "old").unwrap();
        write_atomic_mode(&func.file, b"new\n", 0o600).unwrap();
        assert_eq!(fs::read_to_string(&func.file).unwrap(), "new\n");
        assert_eq!(
            fs::metadata(&func.file).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let left = fs::read_dir(func.file.parent().unwrap()).unwrap().count();
        assert_eq!(left, 1, "only the file itself is left");
    }

    #[test]
    fn a_failed_private_write_is_an_io_error_naming_the_path() {
        let func = files();
        let missing = func.file.parent().unwrap().join("no/such/dir/x.json");
        let err = write_atomic_mode(&missing, b"x", 0o600).unwrap_err();
        assert!(
            matches!(&err, FsError::Io { path, .. } if *path == missing),
            "got {err:?}"
        );
    }

    #[test]
    fn read_json_tells_missing_from_present() {
        let func = files();
        assert_eq!(read_json::<Value>(&func.file).unwrap(), None);
        write_json(&func.file, &json!([1, 2])).unwrap();
        assert_eq!(read_json::<Value>(&func.file).unwrap(), Some(json!([1, 2])));
    }
}
