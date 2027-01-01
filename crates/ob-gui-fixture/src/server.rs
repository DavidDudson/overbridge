use std::collections::BTreeSet;
use std::io::{Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use crate::data;
use crate::host::{self, Host};
use crate::reply::{Reply, Table};
use crate::scenario::Scenario;
use crate::steps::{self, On};
use crate::wire;

/// The GUI sends a few hundred bytes.
const MAX_HEAD: usize = 8 * 1024;
const MAX_BODY: u64 = 8 * 1024;
const ADVANCE_PATH: &str = "/fixture/advance/";
const ENSURE_PATH: &str = "/agent/ensure/";
/// A silent stream gets a keep-alive comment, as obd's heartbeat does.
const HEARTBEAT: Duration = Duration::from_secs(15);
const HELLO_FRAME: &str = ": connected\n\nevent: hello\ndata: {\"schemaVersion\":2}\n\n";
const HELLO_BODY: &str = "{\"version\":\"fixture\",\"protocol\":1}";

pub(crate) struct State {
    pub(crate) host: Host,
    scenario: Scenario,
    table: Arc<Table>,
    seq: u64,
    streams: Vec<mpsc::Sender<String>>,
}

pub(crate) type Shared = Arc<Mutex<State>>;

pub(crate) fn locked(shared: &Shared) -> std::sync::MutexGuard<'_, State> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Dropping it removes its socket.
#[derive(Debug)]
pub struct Server {
    sock: PathBuf,
    session_sock: PathBuf,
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
    let keys: serde_json::Map<String, Value> = state
        .table
        .keys()
        .filter_map(|path| changed_key(path))
        .map(|key| (key, Value::from(state.seq)))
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

    /// The scenario and the table it serves now.
    pub(crate) fn served(&self) -> (Scenario, Arc<Table>) {
        (self.scenario, Arc::clone(&self.table))
    }

    /// Releases the terminals' output waiting on `name` and applies the scenario's step of that name. False when
    /// neither applies.
    pub(crate) fn advance(&mut self, name: &str, args: &Value) -> bool {
        let played = self.host.advance(name);
        let stepped = self.step(On::Advance(name), args);

        played || stepped
    }

    /// Applies the scenario's step for `on`, announcing each view it replaces. False when none applies.
    fn step(&mut self, on: On<'_>, args: &Value) -> bool {
        let changes = steps::changes(self.scenario, &self.table, on, args);
        let applied = !changes.is_empty();
        let table = Arc::make_mut(&mut self.table);
        let keys: Vec<String> = changes
            .into_iter()
            .filter_map(|(path, view)| {
                let key = changed_key(&path);
                table.insert(
                    path,
                    Reply {
                        status: 200,
                        body: view.to_string(),
                    },
                );
                key
            })
            .collect();
        for key in keys {
            self.announce(&key);
        }

        applied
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
        // no longer than `sock`, which already fits a socket address
        let session_sock = sock.with_extension("pty");
        let _stale = std::fs::remove_file(&session_sock);
        let sessions = UnixListener::bind(&session_sock)?;
        let shared = Arc::new(Mutex::new(State {
            host: Host::default(),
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

        let accepting = Arc::clone(&shared);
        std::thread::spawn(move || wire::serve(&sessions, &accepting));

        Ok(Self {
            sock: sock.to_path_buf(),
            session_sock,
            shared,
        })
    }

    #[must_use]
    pub fn sock(&self) -> &Path {
        &self.sock
    }

    /// Where the fake session host listens, as `session.sock` does for obd.
    #[must_use]
    pub fn session_sock(&self) -> &Path {
        &self.session_sock
    }

    #[must_use]
    pub fn scenario(&self) -> Scenario {
        locked(&self.shared).scenario
    }

    /// Runs the scenario's step `name`, as `POST /fixture/advance/<name>` does. False when none applies.
    #[must_use]
    pub fn advance(&self, name: &str) -> bool {
        locked(&self.shared).advance(name, &Value::Null)
    }

    /// Tells every open change stream that every view changed.
    pub fn switch(&self, scenario: Scenario) {
        let mut state = locked(&self.shared);
        state.scenario = scenario;
        state.host = Host::default();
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
        let _gone = std::fs::remove_file(&self.session_sock);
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

/// The action a posted call names, and its arguments.
fn action_of(body: &[u8]) -> Option<(String, Value)> {
    let call: Value = serde_json::from_slice(body).ok()?;
    let action = call.get("action")?.as_str()?.to_owned();

    Some((action, call.get("args").cloned().unwrap_or_default()))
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
        if path.starts_with("/view/ticket?") {
            return table.get("/view/ticket");
        }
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
        ("GET", "/view/config/screensaver") => respond(&mut stream, 200, "{}"),
        ("GET", _) => {
            let reply = served(&table, path).cloned().unwrap_or_else(|| Reply {
                status: 404,
                body: "{\"error\":\"not found\"}".to_owned(),
            });
            respond(&mut stream, reply.status, &reply.body);
        }
        ("POST", data::ACTION_PATH | data::LOG_PATH) => {
            let (status, body) = table
                .get(path)
                .map_or((202, "{}"), |reply| (reply.status, reply.body.as_str()));
            if let Some((action, args)) = action_of(&posted).filter(|_| status < 300) {
                locked(shared).step(On::Action(&action), &args);
            }
            respond(&mut stream, status, body);
        }
        // a stub session takes every switch and command, and changes nothing
        ("POST", chat) if chat.starts_with("/chat/") => respond(&mut stream, 200, "{}"),
        ("POST", other) => match other.strip_prefix(ADVANCE_PATH) {
            Some(name) if locked(shared).advance(name, &Value::Null) => {
                respond(&mut stream, 200, "{}");
            }
            Some(_) => respond(&mut stream, 409, "{\"error\":\"no step applies\"}"),
            None => match other
                .strip_prefix(ENSURE_PATH)
                .and_then(|ws| host::ensure(scenario, &table, ws))
            {
                Some(id) => respond(&mut stream, 200, &json!({ "id": id }).to_string()),
                None => respond(&mut stream, 202, "{}"),
            },
        },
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

    /// One request on the session socket, and the stream its reply line came on.
    fn ask(server: &Server, request: &Value) -> (Value, std::io::BufReader<UnixStream>) {
        let mut stream = UnixStream::connect(server.session_sock()).expect("connects");
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .expect("sets");
        writeln!(stream, "{request}").expect("writes");
        let mut reader = std::io::BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).expect("reads");

        (serde_json::from_str(&line).expect("a JSON reply"), reader)
    }

    fn type_in(server: &Server, id: &str, text: &str) -> Value {
        ask(server, &json!({"op": "input", "id": id, "text": text})).0
    }

    fn attach(server: &Server, id: &str) -> (Value, std::io::BufReader<UnixStream>) {
        ask(server, &json!({"op": "attach", "id": id}))
    }

    /// Output until it ends with `end`.
    fn read_until(stream: &mut std::io::BufReader<UnixStream>, end: &str) -> String {
        let mut decoder = ob_frame::FrameDecoder::default();
        let mut seen = Vec::new();
        let mut chunk = [0_u8; 1024];
        while !seen.ends_with(end.as_bytes()) {
            let count = stream.read(&mut chunk).expect("output");
            assert!(count > 0, "closed before {end:?}: {seen:?}");
            let frames = decoder.push(&chunk[..count]).expect("frames");
            seen.extend(frames.into_iter().flat_map(|frame| match frame {
                ob_frame::Frame::Output(bytes) => bytes,
                ob_frame::Frame::Exit(_) => Vec::new(),
            }));
        }

        String::from_utf8_lossy(&seen).into_owned()
    }

    #[test]
    fn a_client_attaches_types_and_follows_the_script() {
        let server = Server::start(&temp_sock("session"), Scenario::Demo).expect("starts");

        assert_eq!(
            attach(&server, "agent-nope").0,
            json!({"error": "the fixture has no session agent-nope"})
        );
        let (reply, mut attached) = attach(&server, "agent-ws1");
        assert_eq!(reply, json!({"ok": true}));
        read_until(&mut attached, "> ");

        assert_eq!(
            type_in(&server, "agent-ws1", "fix it\r"),
            json!({"ok": true})
        );
        assert_eq!(
            read_until(&mut attached, "retry.rs\r\n"),
            "fix it\r\n* Reading src/planner/retry.rs\r\n"
        );
        assert!(server.advance("agent-edit"));
        read_until(&mut attached, "> ");
        let again = read_until(&mut attach(&server, "agent-ws1").1, "> ");
        assert!(again.contains("fix it"), "{again}");

        server.switch(Scenario::Full);
        assert_eq!(
            ask(&server, &json!({"op": "list"})).0,
            json!({"ok": true, "sessions": []})
        );
    }

    #[test]
    fn enter_at_the_prompt_runs_the_step_it_names() {
        let server = Server::start(&temp_sock("enter"), Scenario::Demo).expect("starts");
        locked(&server.shared).step(On::Action("start"), &json!({"repo": "app", "id": "2"}));
        let prs = || locked(&server.shared).table.get("/view/prs/prs").cloned();
        let before = prs();

        type_in(&server, "agent-gh-app-2", "go\r");
        assert!(server.advance("agent-edit"));
        assert_eq!(prs(), before);
        // another workspace's agent finishing its script opens nothing here
        for text in ["go\r", "\r"] {
            type_in(&server, "agent-ws1", text);
            assert!(server.advance("agent-edit") || text == "\r");
        }
        assert_eq!(prs(), before);
        type_in(&server, "agent-gh-app-2", "\r");

        assert_ne!(prs(), before);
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
        while keys.len() < 69 {
            let line = lines.next().and_then(Result::ok).expect("a frame line");
            if let Some(data) = line.strip_prefix("data: ") {
                let value: Value = serde_json::from_str(data).expect("json");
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

    fn post(sock: &Path, path: &str, body: &str) -> String {
        let mut stream = UnixStream::connect(sock).expect("connects");
        let request = format!(
            "POST {path} HTTP/1.0\r\ncontent-length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).expect("sends");
        let mut reply = String::new();
        stream.read_to_string(&mut reply).expect("replies");

        reply
    }

    /// Every reply and change frame of one demo run.
    fn demo_run(name: &str) -> (Vec<String>, Vec<String>) {
        let sock = temp_sock(name);
        let server = Server::start(&sock, Scenario::Demo).expect("binds");
        let mut stream = UnixStream::connect(&sock).expect("connects");
        stream
            .write_all(b"GET /events HTTP/1.1\r\nhost: t\r\n\r\n")
            .expect("sends");
        let mut lines = std::io::BufReader::new(stream).lines();
        while !lines
            .next()
            .and_then(Result::ok)
            .expect("a frame line")
            .contains("\"keys\"")
        {}
        let start = r#"{"action":"start","args":{"repo":"app","id":"1"}}"#;
        let replies = vec![
            post(&sock, "/v1/action", start),
            post(&sock, "/fixture/advance/pr-opened", ""),
            post(&sock, "/fixture/advance/pr-opened", ""),
            call(&sock, "GET", "/view/sidebar").expect("replies").1,
            call(&sock, "GET", "/view/prs/prs").expect("replies").1,
        ];
        server.switch(Scenario::Empty);
        let mut keys = Vec::new();
        while keys.len() < 14 {
            let line = lines.next().and_then(Result::ok).expect("a frame line");
            if let Some(data) = line.strip_prefix("data: ") {
                let value: Value = serde_json::from_str(data).expect("json");
                keys.push(value["key"].as_str().unwrap_or_default().to_owned());
            }
        }

        (replies, keys)
    }

    #[test]
    fn a_step_announces_only_its_views_and_a_rerun_replies_the_same() {
        let (replies, keys) = demo_run("demo-a");

        assert_eq!(
            keys,
            [
                "sidebar",
                "worklist",
                "top:gh-app-1",
                "turns:gh-app-1",
                "agent:gh-app-1",
                "local:gh-app-1",
                "menu:gh-app-1",
                "diff:gh-app-1",
                "artifacts:gh-app-1",
                "sidebar",
                "top:gh-app-1",
                "prs:prs",
                "worklist",
                "diff:gh-app-1",
            ]
        );
        assert!(replies[1].starts_with("HTTP/1.0 200 "), "{}", replies[1]);
        assert!(replies[2].starts_with("HTTP/1.0 409 "), "{}", replies[2]);
        assert_eq!(demo_run("demo-b").0, replies);
    }
}
