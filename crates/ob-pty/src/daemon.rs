//! The PTY host on a unix socket. obd serves it over its own [`Host`] (never idle), so GUI terminals attach to
//! the sessions the HTTP routes serve; obd's own lock is the single-instance lock.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use crate::host::Host;
use crate::serve::connection;

/// `sockaddr_un` holds 104 bytes on macOS (108 on Linux); stay under the smaller.
const SOCKET_PATH_MAX: usize = 104;

/// Binds `sock` (0600), replacing a socket nobody answers on (a crashed daemon's), never a live one.
///
/// # Errors
/// The path is too long for a socket, a live host answers on it, a stale socket cannot be removed, or bind or chmod fails.
pub fn bind(sock: &Path) -> io::Result<UnixListener> {
    if sock.as_os_str().len() >= SOCKET_PATH_MAX {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "socket path is {} bytes. The limit is {}",
                sock.as_os_str().len(),
                SOCKET_PATH_MAX - 1
            ),
        ));
    }
    if UnixStream::connect(sock).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            format!("{} is served by a live host", sock.display()),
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

/// The daemon may leave after `exit_after` with no running session and no open connection, checked every `check`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Idle {
    pub check: Duration,
    pub exit_after: Duration,
}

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
            // wakes the blocked accept loop to see the flag
            drop(UnixStream::connect(sock));

            return;
        }
    }
}

/// Each connection has its own thread, so a slow or dead client holds up no one.
///
/// Idle exit never kills a session: a running one is not idle.
///
/// # Errors
/// A thread cannot be started, or the socket cannot be removed on the way out.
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
    fn a_stale_socket_is_replaced_and_a_long_path_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("d.sock");
        fs::write(&sock, "left by a crash").unwrap();
        drop(bind(&sock).unwrap());
        assert!(
            UnixStream::connect(&sock).is_err(),
            "the new socket is bound but not accepting"
        );

        let live = bind(&sock).unwrap();
        assert_eq!(
            bind(&sock).unwrap_err().kind(),
            io::ErrorKind::AddrInUse,
            "a socket with a live owner is never replaced"
        );
        drop(live);

        let long = dir.path().join("x".repeat(SOCKET_PATH_MAX));
        assert_eq!(bind(&long).unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}
