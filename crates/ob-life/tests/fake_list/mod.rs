use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use ob_life::SocketApi;

static SERIAL: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct FakeList {
    pub(crate) api: SocketApi,
    sock: PathBuf,
}

fn answer(stream: UnixStream, wanted: &str, body: &str) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    drop(reader.read_line(&mut head));
    let mut line = String::new();

    while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.trim().is_empty() {
        line.clear();
    }
    // a review environment also starts its agent on the server
    let ensured =
        wanted.contains("/prlist/reviews ") && head.starts_with("POST /agent/ensure/review-");
    let (status, reply) = if head.starts_with(wanted) {
        ("200 OK", body)
    } else if ensured {
        ("200 OK", "{}")
    } else {
        ("404 Not Found", "{}")
    };
    let text = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
        reply.len()
    );
    drop(reader.get_mut().write_all(text.as_bytes()));
}

impl FakeList {
    pub(crate) fn start(kind: &str, body: String) -> std::io::Result<Self> {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let sock = PathBuf::from(format!("/tmp/ob-fl-{}-{serial}.sock", std::process::id()));
        drop(std::fs::remove_file(&sock));
        let listener = UnixListener::bind(&sock)?;
        let wanted = format!("GET /view/prlist/{kind} ");

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &wanted, &body);
            }
        });

        Ok(Self {
            api: SocketApi::new(sock.clone(), Vec::new()),
            sock,
        })
    }
}

impl Drop for FakeList {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.sock));
    }
}
