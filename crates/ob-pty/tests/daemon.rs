//! The idle exit of the daemon loop over a scripted terminal: it leaves when nothing runs, and never while a session does.

#[expect(
    dead_code,
    reason = "shared with tests that drive the fake's output and read what it recorded"
)]
mod support;

use std::io;
use std::os::unix::net::UnixStream;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::thread;
use std::time::Duration;

use ob_pty::daemon::{Idle, bind, run};
use ob_pty::{Host, Size};

use support::{FakePty, spec};

const IDLE: Idle = Idle {
    check: Duration::from_millis(10),
    exit_after: Duration::from_millis(30),
};
const DEADLINE: Duration = Duration::from_secs(20);

/// Run the daemon loop on a thread; the receiver yields when it returns.
fn serve(
    host: &Arc<Host>,
    sock: &std::path::Path,
) -> io::Result<std::sync::mpsc::Receiver<io::Result<()>>> {
    let listener = bind(sock)?;
    let (done, ended) = channel();
    let (host, sock) = (Arc::clone(host), sock.to_path_buf());
    thread::spawn(move || done.send(run(&listener, &sock, &host, IDLE)));

    Ok(ended)
}

#[test]
fn with_nothing_running_the_daemon_leaves_and_removes_its_socket() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let sock = dir.path().join("d.sock");
    let host = Arc::new(Host::new(Box::new(FakePty::default()), 1024));

    let ended = serve(&host, &sock)?;

    assert!(
        ended
            .recv_timeout(DEADLINE)
            .is_ok_and(|result| result.is_ok()),
        "it exits cleanly"
    );
    assert!(!sock.exists(), "the socket is gone");

    Ok(())
}

#[test]
fn a_running_session_keeps_it_up_until_the_session_ends() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let sock = dir.path().join("d.sock");
    let pty = FakePty::default();
    let host = Arc::new(Host::new(Box::new(pty.clone()), 1024));
    host.spawn("agent", &spec(), Size::default())
        .map_err(io::Error::other)?;
    let mut fake = pty.take();

    let ended = serve(&host, &sock)?;

    // many idle checks pass while the session runs; the daemon must not have left
    assert!(
        matches!(
            ended.recv_timeout(Duration::from_millis(300)),
            Err(RecvTimeoutError::Timeout)
        ),
        "still serving with a session running"
    );
    assert!(UnixStream::connect(&sock).is_ok(), "and still listening");

    fake.finish(0).map_err(io::Error::other)?;
    assert!(
        ended
            .recv_timeout(DEADLINE)
            .is_ok_and(|result| result.is_ok()),
        "leaves once the session ended"
    );

    Ok(())
}
