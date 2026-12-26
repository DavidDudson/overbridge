use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use ob_life::SocketApi;

static SERIAL: AtomicUsize = AtomicUsize::new(0);

pub(crate) struct FakeTop {
    pub(crate) api: SocketApi,
    sock: PathBuf,
}

fn held(dir: &Path, head: &str) -> Option<String> {
    if head.starts_with("POST /session/workspace/") {
        return Some("{}".to_owned());
    }
    let ws = head
        .strip_prefix("GET /view/top-data/")?
        .split(' ')
        .next()?;

    std::fs::read_to_string(dir.join(format!("{ws}.json"))).ok()
}

fn answer(stream: UnixStream, dir: &Path) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    drop(reader.read_line(&mut head));
    let mut line = String::new();

    while reader.read_line(&mut line).unwrap_or(0) > 0 && !line.trim().is_empty() {
        line.clear();
    }
    let (status, reply) = held(dir, &head).map_or_else(
        || ("404 Not Found", "{}".to_owned()),
        |body| ("200 OK", body),
    );
    let text = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
        reply.len()
    );
    drop(reader.get_mut().write_all(text.as_bytes()));
}

impl FakeTop {
    pub(crate) fn serving(dir: PathBuf) -> std::io::Result<Self> {
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let sock = PathBuf::from(format!("/tmp/ob-ft-{}-{serial}.sock", std::process::id()));
        drop(std::fs::remove_file(&sock));
        let listener = UnixListener::bind(&sock)?;

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &dir);
            }
        });

        Ok(Self {
            api: SocketApi::new(sock.clone(), Vec::new()),
            sock,
        })
    }
}

impl Drop for FakeTop {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.sock));
    }
}
