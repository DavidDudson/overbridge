//! A fake obd on a unix socket: it answers every POST with one canned reply and every GET with another, and notes the bodies
//! posted.

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

use crate::daemon::Daemon;

/// Returns the first line, and the body when the headers name one.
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

fn answer(
    mut stream: UnixStream,
    noted: &Mutex<Vec<Value>>,
    post: &str,
    get: &dyn Fn(&str) -> String,
) {
    let (head, body) = read_request(&stream);
    let text = if head.starts_with("POST") {
        if let Ok(value) = serde_json::from_slice(&body) {
            noted.lock().expect("lock").push(value);
        }
        post.to_owned()
    } else {
        get(&head)
    };
    stream
        .write_all(format!("HTTP/1.0 200 OK\r\n\r\n{text}").as_bytes())
        .expect("writes");
}

/// Returns the bodies posted.
pub(crate) fn fake_obd(
    dir: &Path,
    post: &'static str,
    get: &'static str,
) -> (Daemon, Arc<Mutex<Vec<Value>>>) {
    fake_obd_routed(dir, post, move |_| get.to_owned())
}

/// [`fake_obd`] whose GET reply depends on the request line.
pub(crate) fn fake_obd_routed(
    dir: &Path,
    post: &'static str,
    get: impl Fn(&str) -> String + Send + 'static,
) -> (Daemon, Arc<Mutex<Vec<Value>>>) {
    std::fs::create_dir_all(dir).expect("dir");
    let sock = dir.join("obd.sock");
    let listener = UnixListener::bind(&sock).expect("binds");
    let posted = Arc::new(Mutex::new(Vec::new()));
    let noted = Arc::clone(&posted);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            answer(stream, &noted, post, &get);
        }
    });

    (Daemon::new(sock, Duration::from_secs(2)), posted)
}
