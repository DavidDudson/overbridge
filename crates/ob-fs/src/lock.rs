//! The state lock, a `create_new` file.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use crate::error::LockError;

/// Injected so lock tests need no real sleeps.
pub trait Pace {
    fn now(&self) -> SystemTime;
    fn pause(&self, span: Duration);
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemPace;

impl Pace for SystemPace {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn pause(&self, span: Duration) {
        std::thread::park_timeout(span);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockPolicy {
    wait: Duration,
    stale: Duration,
    poll: Duration,
}

impl LockPolicy {
    #[must_use]
    pub const fn new(wait: Duration, stale: Duration, poll: Duration) -> Self {
        Self { wait, stale, poll }
    }
}

impl Default for LockPolicy {
    /// Wait 15 s, stale after 60 s, retry every 50 ms.
    fn default() -> Self {
        Self::new(
            Duration::from_secs(15),
            Duration::from_secs(60),
            Duration::from_millis(50),
        )
    }
}

/// Dropping it removes the file.
#[derive(Debug)]
pub struct StateLock {
    path: PathBuf,
}

impl StateLock {
    /// Makes the lock's folder if needed. A lock older than the stale time is removed and retried at once.
    ///
    /// # Errors
    ///
    /// [`LockError::Held`] when the lock is still held after the policy's wait; [`LockError::Io`] when the folder or file cannot be created or a stale lock cannot be removed.
    pub fn acquire(path: &Path, policy: LockPolicy, pace: &impl Pace) -> Result<Self, LockError> {
        let io_err = |source: io::Error| LockError::Io {
            path: path.to_path_buf(),
            source,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io_err)?;
        }
        let now = pace.now();
        let deadline = now.checked_add(policy.wait).unwrap_or(now);
        loop {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(_file) => {
                    return Ok(Self {
                        path: path.to_path_buf(),
                    });
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                    contend(path, policy, deadline, pace)?;
                }
                Err(err) => return Err(io_err(err)),
            }
        }
    }
}

impl Drop for StateLock {
    fn drop(&mut self) {
        drop(fs::remove_file(&self.path));
    }
}

fn contend(
    path: &Path,
    policy: LockPolicy,
    deadline: SystemTime,
    pace: &impl Pace,
) -> Result<(), LockError> {
    if is_stale(path, policy.stale, pace.now()) {
        return set_stale_aside(path, |held| is_stale(held, policy.stale, pace.now()))
            .and_then(|aside| aside.map_or(Ok(()), |aside| remove(&aside)))
            .map_err(|source| LockError::Io {
                path: path.to_path_buf(),
                source,
            });
    }
    if pace.now() > deadline {
        return Err(LockError::Held {
            path: path.to_path_buf(),
        });
    }
    pace.pause(policy.poll);

    Ok(())
}

/// Renames a stale lock out of the way, so one waiter alone gets to clear it.
///
/// A lock is a file or a folder. The caller removes what is returned. Removing it in place would also remove the lock a
/// faster waiter just took.
///
/// `stale` is asked again about the renamed lock, and one that turns out to be live is put back. None when there is
/// nothing to clear.
///
/// # Errors
///
/// The lock cannot be renamed or put back.
pub fn set_stale_aside(lock: &Path, stale: impl Fn(&Path) -> bool) -> io::Result<Option<PathBuf>> {
    static ASIDE_SEQ: AtomicU64 = AtomicU64::new(0);

    if !stale(lock) {
        return Ok(None);
    }
    let mut name = lock.as_os_str().to_owned();
    let num = ASIDE_SEQ.fetch_add(1, Ordering::Relaxed);
    name.push(format!(".stale.{}.{num}", std::process::id()));
    let aside = PathBuf::from(name);

    match fs::rename(lock, &aside) {
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        renamed => renamed?,
    }
    if stale(&aside) {
        return Ok(Some(aside));
    }
    put_back(&aside, lock)?;

    Ok(None)
}

/// A lock file is linked back, which never replaces one taken meanwhile; a folder cannot be linked, so it is renamed.
fn put_back(aside: &Path, lock: &Path) -> io::Result<()> {
    if aside.is_dir() {
        return fs::rename(aside, lock);
    }
    match fs::hard_link(aside, lock) {
        Err(err) if err.kind() != ErrorKind::AlreadyExists => Err(err),
        Ok(()) | Err(_) => fs::remove_file(aside),
    }
}

/// A vanished or future-dated file is not stale.
fn is_stale(path: &Path, stale: Duration, now: SystemTime) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age > stale)
}

/// A file already gone is fine.
fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(_) if path.is_dir() => fs::remove_dir(path),
        Err(err) if err.kind() != ErrorKind::NotFound => Err(err),
        Ok(()) | Err(_) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs::File;

    use pretty_assertions::assert_eq;

    use super::*;

    const START: Duration = Duration::from_secs(1_000_000);

    struct Fake {
        now: Cell<SystemTime>,
        pauses: Cell<u32>,
        free_on: Option<(u32, PathBuf)>,
    }

    impl Fake {
        fn at_start() -> Self {
            Self {
                now: Cell::new(SystemTime::UNIX_EPOCH.checked_add(START).unwrap()),
                pauses: Cell::new(0),
                free_on: None,
            }
        }

        fn frees_on(mut self, pause: u32, path: &Path) -> Self {
            self.free_on = Some((pause, path.to_path_buf()));
            self
        }
    }

    impl Pace for Fake {
        fn now(&self) -> SystemTime {
            self.now.get()
        }

        fn pause(&self, span: Duration) {
            self.now.set(self.now.get().checked_add(span).unwrap());
            self.pauses.set(self.pauses.get().saturating_add(1));
            if let Some((pause_number, path)) = &self.free_on
                && *pause_number == self.pauses.get()
            {
                fs::remove_file(path).unwrap();
            }
        }
    }

    fn held_since(path: &Path, age: Duration) {
        let file = File::create(path).unwrap();
        file.set_modified(
            SystemTime::UNIX_EPOCH
                .checked_add(START)
                .unwrap()
                .checked_sub(age)
                .unwrap(),
        )
        .unwrap();
    }

    #[test]
    fn a_free_lock_is_taken_and_released_on_drop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta").join("state.lock");
        let lock = StateLock::acquire(&path, LockPolicy::default(), &Fake::at_start()).unwrap();
        assert!(path.exists(), "lock file exists while held");
        drop(lock);
        assert!(!path.exists(), "lock file is gone after drop");
    }

    #[test]
    fn a_held_lock_is_waited_for_until_it_is_freed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.lock");
        held_since(&path, Duration::ZERO);
        let pace = Fake::at_start().frees_on(3, &path);
        let lock = StateLock::acquire(&path, LockPolicy::default(), &pace).unwrap();
        assert_eq!(pace.pauses.get(), 3, "pauses before the holder let go");
        drop(lock);
    }

    #[test]
    fn a_stale_directory_lock_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.lock");

        fs::create_dir_all(&path).unwrap();
        remove(&path).unwrap();

        assert!(!path.exists());
    }

    #[test]
    fn a_lock_that_turns_out_live_once_set_aside_is_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.lock");
        File::create(&path).unwrap();

        // stale by name only: what a waiter sees when another took the lock between its look and its rename
        let cleared = set_stale_aside(&path, |at| at == path).unwrap();

        assert_eq!(cleared, None);
        assert_eq!(
            fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect::<Vec<_>>(),
            [path]
        );
    }

    #[test]
    fn a_stale_lock_is_replaced_without_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.lock");
        held_since(&path, Duration::from_secs(61));
        let pace = Fake::at_start();
        let lock = StateLock::acquire(&path, LockPolicy::default(), &pace).unwrap();
        assert_eq!(pace.pauses.get(), 0, "no pause for a stale lock");
        drop(lock);
    }

    #[test]
    fn a_lock_held_past_the_wait_is_an_error_naming_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.lock");
        held_since(&path, Duration::ZERO);
        let pace = Fake::at_start();
        let err = StateLock::acquire(&path, LockPolicy::default(), &pace).unwrap_err();
        assert!(matches!(err, LockError::Held { .. }), "got {err:?}");
        assert_eq!(
            err.to_string(),
            format!(
                "state is locked ({}). If no ws command runs, delete it",
                path.display()
            )
        );
        assert_eq!(
            pace.pauses.get(),
            301,
            "15 s of 50 ms polls, then one more look"
        );
        assert!(path.exists(), "someone else's lock is left alone");
    }
}
