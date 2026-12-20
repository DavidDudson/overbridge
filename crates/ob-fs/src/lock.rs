//! The state lock: a file made with `create_new` (`wx` in Node), stale after a minute, waited on for 15 s.

use std::fs::{self, OpenOptions};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::error::LockError;

/// Time and waiting, injected so lock tests need no real sleeps.
pub trait Pace {
    /// The current wall-clock time.
    fn now(&self) -> SystemTime;
    /// Wait `span` before the next attempt.
    fn pause(&self, span: Duration);
}

/// The real clock and a real sleep.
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

/// How long to wait for the lock, when to call it abandoned, and how often to retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LockPolicy {
    wait: Duration,
    stale: Duration,
    poll: Duration,
}

impl LockPolicy {
    /// A policy with explicit times.
    #[must_use]
    pub const fn new(wait: Duration, stale: Duration, poll: Duration) -> Self {
        Self { wait, stale, poll }
    }
}

impl Default for LockPolicy {
    /// The numbers `src/state.ts` uses: wait 15 s, stale after 60 s, retry every 50 ms.
    fn default() -> Self {
        Self::new(
            Duration::from_secs(15),
            Duration::from_secs(60),
            Duration::from_millis(50),
        )
    }
}

/// A held lock; dropping it removes the file.
#[derive(Debug)]
pub struct StateLock {
    path: PathBuf,
}

impl StateLock {
    /// Take the lock at `path`, making its folder if needed.
    ///
    /// A lock file older than the policy's stale time is removed and the take retried at once.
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

/// One round after finding the lock held: clear it if stale, else give up past the deadline or pause.
fn contend(
    path: &Path,
    policy: LockPolicy,
    deadline: SystemTime,
    pace: &impl Pace,
) -> Result<(), LockError> {
    if is_stale(path, policy.stale, pace.now()) {
        return remove(path).map_err(|source| LockError::Io {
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

/// Whether the lock file was last touched more than `stale` before `now`; a vanished or future-dated file is not stale.
fn is_stale(path: &Path, stale: Duration, now: SystemTime) -> bool {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|modified| now.duration_since(modified).ok())
        .is_some_and(|age| age > stale)
}

/// `rm -f`: a file that is already gone is fine.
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

    /// A clock that only moves when told, and removes the lock on a chosen pause.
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
                "state is locked ({}); delete it if no ws command is running",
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
