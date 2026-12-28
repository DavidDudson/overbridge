use std::collections::BTreeSet;
use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::data;
use crate::reply::{Reply, Table};
use crate::scenario::Scenario;

/// The GUI sends a few hundred bytes.
const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: u64 = 8 * 1024;
/// A silent stream gets a keep-alive comment, as obd's heartbeat does.
const HEARTBEAT: Duration = Duration::from_secs(15);
const HELLO_FRAME: &str = ": connected\n\nevent: hello\ndata: {\"schemaVersion\":2}\n\n";
const HELLO_BODY: &str = "{\"version\":\"fixture\",\"protocol\":1}";

struct State {
    scenario: Scenario,
    table: Arc<Table>,
    seq: u64,
    streams: Vec<mpsc::Sender<String>>,
}

type Shared = Arc<Mutex<State>>;

fn locked(shared: &Shared) -> std::sync::MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Dropping it removes its socket.
#[derive(Debug)]
pub struct Server {
    sock: PathBuf,
    shared: Shared,
}

impl std::fmt::Debug for State {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("State")
            .field("scenario", &self.scenario)
            .field("streams", &self.streams.len())
            .finish_non_exhaustive()
    }
}

/// `/view/top/w1` is `top:w1`, `/view/stats` is `stats`.
fn changed_key(path: &str) -> Option<String> {
    let rest = path.strip_prefix("/view/")?;
    if rest == "perf/checks" {
        return Some("checks".to_owned());
    }
    Some(match rest.strip_prefix("checks/") {
        Some("queue") => "checks:queue".to_owned(),
        Some(_history) => "checks:history".to_owned(),
        None => rest.replacen('/', ":", 1),
    })
}

/// The current seq and each served view's last changed seq. The window reads every view on it, so one that connects after a
/// `switch` still shows the scenario.
fn snapshot_frame(state: &State) -> String {
    let keys: serde_json::Map<String, serde_json::Value> = state
        .table
        .keys()
        .filter_map(|path| changed_key(path))
        .map(|key| (key, serde_json::Value::from(state.seq)))
        .collect();
    let data = serde_json::json!({ "seq": state.seq, "keys": keys });

    format!("event: snapshot\nid: {}\ndata: {data}\n\n", state.seq)
}

impl State {
    fn announce(&mut self, key: &str) {
        self.seq = self.seq.saturating_add(1);
        let frame = changed_frame(key, self.seq);
        self.streams
            .retain(|stream| stream.send(frame.clone()).is_ok());
    }

    /// Serves armada `name` as paused or running from now on, so a press shows its result.
    fn pause(&mut self, name: &str, pause: bool) {
        let Some(reply) = Arc::make_mut(&mut self.table).get_mut(data::ARMADAS_PATH) else {
            return;
        };
        let Ok(mut view) = serde_json::from_str::<serde_json::Value>(&reply.body) else {
            return;
        };
        view.get_mut("armadas")
            .and_then(serde_json::Value::as_array_mut)
            .into_iter()
            .flatten()
            .filter(|armada| armada.get("name").and_then(serde_json::Value::as_str) == Some(name))
            .filter_map(serde_json::Value::as_object_mut)
            .for_each(|armada| {
                armada.insert("paused".to_owned(), pause.into());
            });
        reply.body = view.to_string();
        self.announce("armadas");
    }

    /// Returns the snapshot frame under the same lock, so no change falls between the two.
    fn subscribe(&mut self, stream: mpsc::Sender<String>) -> String {
        self.streams.push(stream);

        snapshot_frame(self)
    }
}

fn changed_frame(key: &str, seq: u64) -> String {
    let data = serde_json::json!({ "key": key, "seq": seq });
    format!("event: changed\nid: {seq}\ndata: {data}\n\n")
}

impl Server {
    /// Replaces a stale socket file at `sock` and serves on its own threads.
    ///
    /// # Errors
    /// Binding the socket fails.
    pub fn start(sock: &Path, scenario: Scenario) -> std::io::Result<Self> {
        let _stale = std::fs::remove_file(sock);
        let listener = UnixListener::bind(sock)?;
        let shared = Arc::new(Mutex::new(State {
            scenario,
            table: Arc::new(data::table(scenario)),
            seq: 0,
            streams: Vec::new(),
        }));
        let accepting = Arc::clone(&shared);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let connection = Arc::clone(&accepting);
                std::thread::spawn(move || handle(stream, &connection));
            }
        });

        Ok(Self {
            sock: sock.to_path_buf(),
            shared,
        })
    }

    #[must_use]
    pub fn sock(&self) -> &Path {
        &self.sock
    }

    #[must_use]
    pub fn scenario(&self) -> Scenario {
        locked(&self.shared).scenario
    }

    /// Tells every open change stream that every view changed.
    pub fn switch(&self, scenario: Scenario) {
        let mut state = locked(&self.shared);
        state.scenario = scenario;
        state.table = Arc::new(data::table(scenario));
        let keys: BTreeSet<String> = state
            .table
            .keys()
            .filter_map(|path| changed_key(path))
            .collect();
        for key in keys {
            state.announce(&key);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _gone = std::fs::remove_file(&self.sock);
    }
}

fn request_line(head: &str) -> Option<(&str, &str)> {
    let mut words = head.lines().next()?.split(' ');
    let method = words.next()?;
    let target = words.next()?;

    Some((method, target.split('?').next().unwrap_or(target)))
}

/// None for a client that goes quiet or sends too much.
fn read_head(stream: &mut UnixStream) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() > MAX_HEAD || stream.read(&mut byte).ok()? != 1 {
            return None;
        }
        head.extend_from_slice(&byte);
    }

    Some(String::from_utf8_lossy(&head).into_owned())
}

fn read_body(stream: &mut UnixStream, head: &str) -> Vec<u8> {
    let length = head
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let mut body = Vec::new();
    let _read = stream.take(length.min(MAX_BODY)).read_to_end(&mut body);

    body
}

/// The armada a posted action pauses (`true`) or resumes.
fn paused_by(body: &[u8]) -> Option<(String, bool)> {
    let call: serde_json::Value = serde_json::from_slice(body).ok()?;
    let pause = match call.get("action")?.as_str()? {
        "armada-pause" => true,
        "armada-resume" => false,
        _ => return None,
    };

    Some((call.pointer("/args/name")?.as_str()?.to_owned(), pause))
}

fn respond(stream: &mut UnixStream, status: u16, body: &str) {
    let text = format!(
        "HTTP/1.0 {status} Fixture\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let _sent = stream.write_all(text.as_bytes());
}

fn served<'table>(table: &'table Table, path: &str) -> Option<&'table Reply> {
    table.get(path).or_else(|| {
        let (view, _window) = path
            .starts_with("/view/checks/")
            .then(|| path.rsplit_once('/'))
            .flatten()?;

        table.get(view)
    })
}

fn handle(mut stream: UnixStream, shared: &Shared) {
    let Some(head) = read_head(&mut stream) else {
        return;
    };
    let (scenario, table) = {
        let state = locked(shared);
        (state.scenario, Arc::clone(&state.table))
    };
    if scenario == Scenario::Offline {
        return;
    }
    let Some((method, path)) = request_line(&head) else {
        return respond(&mut stream, 400, "{\"error\":\"bad request\"}");
    };
    let posted = if method == "POST" {
        read_body(&mut stream, &head)
    } else {
        Vec::new()
    };
    match (method, path) {
        ("GET", "/events") => follow(stream, shared),
        ("GET", "/v1/hello") => respond(&mut stream, 200, HELLO_BODY),
        ("GET", _) => {
            let reply = served(&table, path).cloned().unwrap_or_else(|| Reply {
                status: 404,
                body: "{\"error\":\"not found\"}".to_owned(),
            });
            respond(&mut stream, reply.status, &reply.body);
        }
        ("POST", data::ACTION_PATH | data::LOG_PATH | data::ENSURE_ROOT_PATH) => {
            let (status, body) = table
                .get(path)
                .map_or((202, "{}"), |reply| (reply.status, reply.body.as_str()));
            if let Some((name, pause)) = paused_by(&posted).filter(|_| status < 300) {
                locked(shared).pause(&name, pause);
            }
            respond(&mut stream, status, body);
        }
        _ => respond(&mut stream, 202, "{}"),
    }
}

/// The hello frame, then what `switch` sends, with a comment while quiet.
fn follow(mut stream: UnixStream, shared: &Shared) {
    let (tx, rx) = mpsc::channel();
    let snapshot = locked(shared).subscribe(tx);
    let head =
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\n\r\n";
    if stream.write_all(head.as_bytes()).is_err()
        || stream.write_all(HELLO_FRAME.as_bytes()).is_err()
        || stream.write_all(snapshot.as_bytes()).is_err()
    {
        return;
    }
    loop {
        let frame = match rx.recv_timeout(HEARTBEAT) {
            Ok(frame) => frame,
            Err(RecvTimeoutError::Timeout) => ": ping\n\n".to_owned(),
            Err(RecvTimeoutError::Disconnected) => return,
        };
        if stream.write_all(frame.as_bytes()).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead as _;

    use pretty_assertions::assert_eq;

    use super::*;

    fn temp_sock(name: &str) -> PathBuf {
        let dir = PathBuf::from("/tmp").join(format!("obgf-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_default();
        dir.join("s.sock")
    }

    #[test]
    fn a_changed_path_names_the_key_the_window_knows() {
        let keys = [
            "/view/top/w1",
            "/view/stats",
            "/view/perf/checks",
            "/status",
        ]
        .map(changed_key);

        assert_eq!(
            keys,
            [
                Some("top:w1".to_owned()),
                Some("stats".to_owned()),
                Some("checks".to_owned()),
                None
            ]
        );
    }

    /// Status line and body of one HTTP/1.0 exchange.
    fn call(sock: &Path, method: &str, path: &str) -> Option<(String, String)> {
        let mut stream = UnixStream::connect(sock).ok()?;
        stream
            .write_all(format!("{method} {path} HTTP/1.0\r\nhost: t\r\n\r\n").as_bytes())
            .ok()?;
        let mut raw = String::new();
        stream.read_to_string(&mut raw).ok()?;
        let (head, body) = raw.split_once("\r\n\r\n")?;

        Some((head.lines().next()?.to_owned(), body.to_owned()))
    }

    #[test]
    fn a_view_is_served_a_missing_one_is_404_and_a_post_is_accepted() {
        let sock = temp_sock("views");
        let _server = Server::start(&sock, Scenario::Full).expect("binds");

        let sidebar = call(&sock, "GET", "/view/sidebar").expect("replies");
        assert_eq!(sidebar.0, "HTTP/1.0 200 Fixture");
        assert!(
            sidebar.1.contains("\"ws1\""),
            "the sidebar names its workspaces"
        );
        assert_eq!(
            call(&sock, "GET", "/view/config/gui-views"),
            Some((
                "HTTP/1.0 404 Fixture".to_owned(),
                "{\"error\":\"not found\"}".to_owned()
            ))
        );
        assert_eq!(
            call(&sock, "POST", "/refresh/top/ws1"),
            Some(("HTTP/1.0 202 Fixture".to_owned(), "{}".to_owned()))
        );
    }

    #[test]
    fn a_posted_pause_shows_the_armada_paused() {
        let sock = temp_sock("pause");
        let _server = Server::start(&sock, Scenario::ArmadaRunning).expect("binds");
        let body = r#"{"action":"armada-pause","args":{"name":"night"}}"#;
        let mut stream = UnixStream::connect(&sock).expect("connects");
        let posted = format!(
            "POST /v1/action HTTP/1.0\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(posted.as_bytes()).expect("sends");
        stream.read_to_string(&mut String::new()).expect("replies");

        let armadas = call(&sock, "GET", "/view/armadas").expect("replies");

        assert!(armadas.1.contains(r#""paused":true"#), "{}", armadas.1);
    }

    #[test]
    fn offline_drops_the_connection_without_a_reply() {
        let sock = temp_sock("offline");
        let _server = Server::start(&sock, Scenario::Offline).expect("binds");

        assert_eq!(call(&sock, "GET", "/view/sidebar"), None);
    }

    #[test]
    fn switching_announces_every_view_on_an_open_stream() {
        let sock = temp_sock("stream");
        let server = Server::start(&sock, Scenario::Empty).expect("binds");
        let mut stream = UnixStream::connect(&sock).expect("connects");
        stream
            .write_all(b"GET /events HTTP/1.1\r\nhost: t\r\n\r\n")
            .expect("sends");
        let mut lines = std::io::BufReader::new(stream).lines();
        let mut snapshot = String::new();
        while !snapshot.contains("\"keys\"") {
            snapshot = lines.next().and_then(Result::ok).expect("a frame line");
        }
        assert!(
            snapshot.contains("\"sidebar\":0"),
            "the snapshot names the views: {snapshot}"
        );

        server.switch(Scenario::Waiting);
        let mut keys = Vec::new();
        while keys.len() < 50 {
            let line = lines.next().and_then(Result::ok).expect("a frame line");
            if let Some(data) = line.strip_prefix("data: ") {
                let value: serde_json::Value = serde_json::from_str(data).expect("json");
                keys.push(value["key"].as_str().unwrap_or_default().to_owned());
            }
        }

        assert_eq!(server.scenario(), Scenario::Waiting);
        assert_eq!(keys.first().map(String::as_str), Some("agent:ws1"));
        assert!(
            keys.contains(&"sidebar".to_owned()),
            "the sidebar changed: {keys:?}"
        );
        let checks: Vec<&str> = keys
            .iter()
            .filter(|key| key.starts_with("checks:"))
            .map(String::as_str)
            .collect();
        assert_eq!(checks, ["checks:history", "checks:queue"]);
        assert!(
            keys.contains(&"top:ws2".to_owned()),
            "a workspace view changed: {keys:?}"
        );
    }
}
