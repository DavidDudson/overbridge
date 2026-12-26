//! A fake session host on `<root>/.overbridge/session.sock`, holding the one session `agent-ws1`.

use std::collections::VecDeque;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex};

/// How the host takes one attach.
pub(crate) enum Attach {
    Refuse,
    Exit,
    Hold,
}

#[derive(Default)]
pub(crate) struct Host {
    attaches: VecDeque<Attach>,
    pub(crate) running: bool,
}

fn take(mut stream: UnixStream, host: &Mutex<Host>) {
    let mut line = String::new();
    BufReader::new(stream.try_clone().expect("clones"))
        .read_line(&mut line)
        .expect("reads");
    if line.contains(r#""op":"list""#) {
        let running = host.lock().expect("lock").running;
        let reply = serde_json::json!({
            "ok": true,
            "sessions": [{"id": "agent-ws1", "running": running}],
        });
        writeln!(stream, "{reply}").expect("writes");
    } else if line.contains(r#""op":"attach""#) {
        let next = host.lock().expect("lock").attaches.pop_front();
        attach(stream, &next.unwrap_or(Attach::Hold));
    } else {
        writeln!(stream, r#"{{"ok":true}}"#).unwrap_or_default();
    }
}

fn attach(mut stream: UnixStream, how: &Attach) {
    if matches!(how, Attach::Refuse) {
        writeln!(stream, r#"{{"error":"no session"}}"#).expect("writes");
        return;
    }
    writeln!(stream, r#"{{"ok":true}}"#).expect("writes");
    if matches!(how, Attach::Exit) {
        // an exit frame: tag 1, the length, the JSON
        stream
            .write_all(b"\x01\x00\x00\x00\x0a{\"code\":0}")
            .expect("writes");
        return;
    }
    // open until the pane hangs up
    std::thread::spawn(move || stream.read_to_end(&mut Vec::new()));
}

/// Attaches past the script are held open.
pub(crate) fn fake_host(
    root: &Path,
    attaches: impl IntoIterator<Item = Attach>,
) -> Arc<Mutex<Host>> {
    let folder = root.join(".overbridge");
    std::fs::create_dir_all(&folder).expect("dir");
    let listener = UnixListener::bind(folder.join("session.sock")).expect("binds");
    let host = Arc::new(Mutex::new(Host {
        attaches: attaches.into_iter().collect(),
        running: true,
    }));
    let shared = Arc::clone(&host);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            take(stream, &shared);
        }
    });

    host
}
