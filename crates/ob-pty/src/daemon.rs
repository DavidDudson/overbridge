//! The life of `ptyd`: one instance per socket, a bound socket, and the idle exit.
//!
//! The single-instance lock is an exclusive `flock` on `<socket>.lock` that the process holds until it ends, so a crash
//! releases it and no pid file can go stale. obd's pid-file lock lives in a crate above this one, which may not depend on it.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use rustix::fs::{FlockOperation, flock};
use rustix::io::Errno;

use crate::host::Host;
use crate::serve::connection;

/// `sockaddr_un` holds 104 bytes on macOS (108 on Linux); stay under the smaller.
const SOCKET_PATH_MAX: usize = 104;

/// The held single-instance lock; it is released when this is dropped or the process ends.
#[derive(Debug)]
pub struct Lock {
    _file: File,
}

fn lock_path(sock: &Path) -> PathBuf {
    let mut name = sock.as_os_str().to_owned();
    name.push(".lock");

    PathBuf::from(name)
}

/// Take the lock for `sock`; `None` when a live daemon holds it.
///
/// # Errors
///
/// Returns `Err` when the lock file cannot be created or locked.
pub fn take_lock(sock: &Path) -> io::Result<Option<Lock>> {
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(sock))?;
    match flock(&file, FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(Some(Lock { _file: file })),
        Err(Errno::WOULDBLOCK) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Bind `sock` (0600). The caller holds the lock, so a socket already there is a crashed daemon's.
///
/// # Errors
///
/// Returns `Err` when the path is too long for a socket, a stale socket cannot be removed, or the bind or chmod fails.
pub fn bind(sock: &Path) -> io::Result<UnixListener> {
    if sock.as_os_str().len() >= SOCKET_PATH_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "socket path is {} bytes; the limit is {}",
                sock.as_os_str().len(),
                SOCKET_PATH_MAX - 1
            ),
        ));
    }
    match fs::remove_file(sock) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let listener = UnixListener::bind(sock)?;
    fs::set_permissions(sock, fs::Permissions::from_mode(0o600))?;

    Ok(listener)
}

/// When the daemon may leave: after `exit_after` of no running session and no open connection, checked every `check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Idle {
    pub check: Duration,
    pub exit_after: Duration,
}

/// Counts open connections; dropping it takes one off.
struct Open(Arc<AtomicUsize>);

impl Open {
    fn new(count: &Arc<AtomicUsize>) -> Self {
        count.fetch_add(1, Ordering::SeqCst);

        Self(Arc::clone(count))
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Look every `idle.check`; when nothing has run or been connected for `idle.exit_after`, stop the accept loop.
fn watch_idle(host: &Host, open: &AtomicUsize, stop: &AtomicBool, sock: &Path, idle: Idle) {
    let mut quiet = 0_u32;
    loop {
        thread::park_timeout(idle.check);
        if host.busy() || open.load(Ordering::SeqCst) > 0 {
            quiet = 0;
        } else {
            quiet = quiet.saturating_add(1);
        }
        if idle.check.saturating_mul(quiet) >= idle.exit_after {
            stop.store(true, Ordering::SeqCst);
            // the accept loop is blocked: one connection wakes it to see the flag
            drop(UnixStream::connect(sock));

            return;
        }
    }
}

/// Accept connections on `listener` until the idle watch ends the daemon, then remove the socket.
///
/// Each connection is served on a thread of its own, so a slow or dead client holds up no one. Sessions run until they exit
/// or the daemon is told to stop them; leaving idle never kills a running one, because a running session is not idle.
///
/// # Errors
///
/// Returns `Err` when a thread cannot be started or the socket cannot be removed on the way out.
pub fn run(listener: &UnixListener, sock: &Path, host: &Arc<Host>, idle: Idle) -> io::Result<()> {
    let open = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let watcher = {
        let (host, open, stop, sock) = (
            Arc::clone(host),
            Arc::clone(&open),
            Arc::clone(&stop),
            sock.to_path_buf(),
        );
        thread::Builder::new()
            .name("ptyd-idle".into())
            .spawn(move || watch_idle(&host, &open, &stop, &sock, idle))?
    };
    for stream in listener.incoming() {
        if stop.load(Ordering::SeqCst) {
            break;
        }
        let Ok(stream) = stream else { continue };
        let (host, guard) = (Arc::clone(host), Open::new(&open));
        thread::Builder::new()
            .name("ptyd-conn".into())
            .spawn(move || {
                // a client that leaves mid-stream is the normal end of an attach
                drop(connection(&host, stream));
                drop(guard);
            })?;
    }
    watcher.thread().unpark();
    fs::remove_file(sock)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_daemon_cannot_take_the_lock_until_the_first_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("d.sock");

        let first = take_lock(&sock).unwrap();
        assert!(first.is_some(), "the first start takes it");
        assert!(
            take_lock(&sock).unwrap().is_none(),
            "a live holder keeps it"
        );
        drop(first);
        assert!(
            take_lock(&sock).unwrap().is_some(),
            "a released lock is free"
        );
    }

    #[test]
    fn a_stale_socket_is_replaced_and_a_long_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("d.sock");
        fs::write(&sock, "left by a crash").unwrap();
        drop(bind(&sock).unwrap());
        assert!(
            UnixStream::connect(&sock).is_err(),
            "the new socket is bound but not accepting"
        );

        let long = dir.path().join("x".repeat(SOCKET_PATH_MAX));
        assert_eq!(bind(&long).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}
