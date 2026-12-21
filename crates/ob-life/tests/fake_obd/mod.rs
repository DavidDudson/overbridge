//! A stand-in for obd's session writer: it answers `POST /session/<id>/input` and records what was typed.

use std::io::{BufRead, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use ob_life::SocketApi;

static SERIAL: AtomicUsize = AtomicUsize::new(0);

/// A listener on a short `/tmp` socket (`sockaddr_un` has a length limit); the sessions it knows answer 200, any other 404.
pub(crate) struct FakeObd {
    pub(crate) api: SocketApi,
    typed: Arc<Mutex<Vec<(String, String)>>>,
    sock: PathBuf,
}

/// The content length the header lines of a request carry; reading stops at the blank line.
fn content_length(reader: &mut impl BufRead) -> usize {
    let mut length = 0_usize;

    loop {
        let mut line = String::new();

        if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
            return length;
        }

        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
    }
}

/// Answer one request: 200 and a record of the body for a known path, 404 for any other.
fn answer(stream: UnixStream, known: &[String], log: &Mutex<Vec<(String, String)>>) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();

    drop(reader.read_line(&mut head));
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut body = vec![0_u8; content_length(&mut reader)];

    drop(reader.read_exact(&mut body));
    let status = if known.contains(&path) {
        log.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path, String::from_utf8_lossy(&body).into_owned()));
        "200 OK"
    } else {
        "404 Not Found"
    };
    let reply = format!("HTTP/1.1 {status}\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{{}}");

    drop(reader.get_mut().write_all(reply.as_bytes()));
}

impl FakeObd {
    pub(crate) fn start(sessions: &[&str]) -> std::io::Result<Self> {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let sock = PathBuf::from(format!("/tmp/ob-fo-{}-{serial}.sock", std::process::id()));
        drop(std::fs::remove_file(&sock));
        let listener = UnixListener::bind(&sock)?;
        let typed = Arc::new(Mutex::new(Vec::new()));
        let known: Vec<String> = sessions
            .iter()
            .map(|id| format!("/session/{id}/input"))
            .collect();
        let log = Arc::clone(&typed);

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &known, &log);
            }
        });

        Ok(Self {
            api: SocketApi::new(sock.clone(), Vec::new()),
            typed,
            sock,
        })
    }

    /// Every (path, body) written to a known session, in order.
    pub(crate) fn typed(&self) -> Vec<(String, String)> {
        self.typed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for FakeObd {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.sock));
    }
}
