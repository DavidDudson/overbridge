//! A fake obd on a unix socket, for the tests of the shell's hosts: it answers every POST with one canned reply, every GET with
//! another, and notes the bodies it was posted.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::daemon::Daemon;

/// Reads one request: its first line, and its body when the headers name one.
fn read_request(stream: &UnixStream) -> (String, Vec<u8>) {
    let mut reader = BufReader::new(stream.try_clone().expect("clones"));
    let mut head = String::new();
    reader.read_line(&mut head).expect("reads");
    let mut length = 0_usize;
    loop {
        let mut header = String::new();
        reader.read_line(&mut header).expect("reads");
        if header.trim().is_empty() {
            break;
        }
        if let Some(text) = header.to_ascii_lowercase().strip_prefix("content-length: ") {
            length = text.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0_u8; length];
    reader.read_exact(&mut body).expect("body");

    (head, body)
}

fn answer(mut stream: UnixStream, noted: &Mutex<Vec<Value>>, post: &str, get: &str) {
    let (head, body) = read_request(&stream);
    let text = if head.starts_with("POST") {
        if let Ok(value) = serde_json::from_slice(&body) {
            noted.lock().expect("lock").push(value);
        }
        post
    } else {
        get
    };
    stream
        .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{text}").as_bytes())
        .expect("writes");
}

/// An obd under `dir` that answers a POST with `post` and a GET with `get`; the bodies it was posted.
pub(crate) fn fake_obd(
    dir: &Path,
    post: &'static str,
    get: &'static str,
) -> (Daemon, Arc<Mutex<Vec<Value>>>) {
    std::fs::create_dir_all(dir).expect("dir");
    let sock = dir.join("obd.sock");
    let listener = UnixListener::bind(&sock).expect("binds");
    let posted = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&posted);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            answer(stream, &noted, post, get);
        }
    });

    (Daemon::new(sock, Duration::from_secs(2)), posted)
}
