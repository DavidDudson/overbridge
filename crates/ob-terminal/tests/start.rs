//! A client with a starter brings the host up on demand: it starts it once when the socket is dead, then connects.

use std::error::Error;
use std::io::{self, BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use ob_terminal::{ClientConfig, PtydClient, SessionError};
use pretty_assertions::assert_eq;

fn socket(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("obt-start-{}-{name}.sock", std::process::id()))
}

/// The host the starter launches: bound before this returns, answering one `list` with a running session.
fn host_comes_up(sock: &Path) -> io::Result<()> {
    let listener = UnixListener::bind(sock)?;
    thread::spawn(move || -> io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let mut line = String::new();
        BufReader::new(stream.try_clone()?).read_line(&mut line)?;

        stream.write_all(b"{\"ok\":true,\"sessions\":[{\"id\":\"agent-w\",\"running\":true}]}\n")
    });

    Ok(())
}

#[test]
fn a_dead_socket_starts_the_host_once_and_the_call_goes_through() -> Result<(), Box<dyn Error>> {
    let sock = socket("up");
    drop(std::fs::remove_file(&sock));
    let started = Arc::new(AtomicUsize::new(0));
    let (count, path) = (Arc::clone(&started), sock.clone());
    let client = PtydClient::new(&sock, ClientConfig::default()).with_starter(move || {
        count.fetch_add(1, Ordering::SeqCst);
        drop(host_comes_up(&path));
    });

    assert!(client.running("agent-w")?);
    assert_eq!(started.load(Ordering::SeqCst), 1);
    drop(std::fs::remove_file(&sock));

    Ok(())
}

#[test]
fn a_starter_that_brings_nothing_up_leaves_the_connection_error() {
    let sock = socket("never");
    drop(std::fs::remove_file(&sock));
    let client = PtydClient::new(&sock, ClientConfig::default()).with_starter(|| {});

    assert!(matches!(
        client.running("agent-w"),
        Err(SessionError::Io(_))
    ));
}

#[test]
fn without_a_starter_a_dead_socket_is_an_error_at_once() {
    let sock = socket("none");
    drop(std::fs::remove_file(&sock));

    assert!(matches!(
        PtydClient::new(&sock, ClientConfig::default()).running("agent-w"),
        Err(SessionError::Io(_))
    ));
}
