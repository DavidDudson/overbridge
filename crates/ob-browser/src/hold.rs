//! Shares the browser's debugging pipe with several clients over a unix socket.
//!
//! [`serve`] keeps the one pair of ends and relays `NUL`-framed CDP, so an agent's `DevTools` client and the window reach that workspace's browser and no other.
//! The socket sits in a folder only its owner can enter and is itself 0600.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use crate::cdp::MAX_MESSAGE_BYTES;
use rustix::event::{PollFd, PollFlags, poll};
use rustix::io::Errno;
use rustix::process::Pid;

use crate::launch::{BROWSER_TMPDIR, NameError, plain};
use crate::mux::{Action, ClientId, Mux, Out};

const READ_BYTES: usize = 64 * 1024;
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);

/// Short because a unix socket path is capped near 100 bytes; private to `uid`.
#[must_use]
pub fn socket_dir(uid: u32) -> PathBuf {
    Path::new(BROWSER_TMPDIR).join(format!("overbridge-cdp-{uid}"))
}

#[must_use]
pub fn user_socket_dir() -> PathBuf {
    socket_dir(rustix::process::getuid().as_raw())
}

/// `@` is no part of a plain name, so two pairs never share a path.
///
/// # Errors
///
/// A repo or workspace name that is not a plain name.
pub fn socket_path(dir: &Path, repo: &str, workspace: &str) -> Result<PathBuf, NameError> {
    plain("repo", repo)?;
    plain("workspace", workspace)?;

    Ok(dir.join(format!("{repo}@{workspace}.sock")))
}

/// Refuses a socket folder another user could have made or can write in: they would get to be the browser.
///
/// # Errors
///
/// The folder is missing, a link, someone else's, or writable by others.
pub fn private_folder(socket: &Path) -> std::io::Result<()> {
    let dir = socket.parent().unwrap_or(socket);

    if owned(dir)?.mode() & 0o022 == 0 {
        return Ok(());
    }

    Err(refused(dir))
}

/// Connects to a holder's socket, only through a [`private_folder`].
///
/// # Errors
///
/// The folder is not private, or nothing listens.
pub fn connect(socket: &Path) -> std::io::Result<UnixStream> {
    private_folder(socket)?;

    UnixStream::connect(socket)
}

fn owned(dir: &Path) -> std::io::Result<std::fs::Metadata> {
    let found = std::fs::symlink_metadata(dir)?;

    if found.is_dir() && found.uid() == rustix::process::getuid().as_raw() {
        return Ok(found);
    }

    Err(refused(dir))
}

fn refused(dir: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("{} is not this user's private folder", dir.display()),
    )
}

/// Replaces a stale socket; the folder is made 0700 and the socket 0600.
///
/// # Errors
///
/// The folder or the socket could not be made.
pub fn bind(path: &Path) -> std::io::Result<UnixListener> {
    if let Some(dir) = path.parent() {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        owned(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }

    if path.exists() {
        std::fs::remove_file(path)?;
    }

    let listener = UnixListener::bind(path)?;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;

    Ok(listener)
}

/// A client that lets this many messages pile up is dropped, so it cannot stall the others.
const BACKLOG: usize = 1024;
/// The browser's own messages are not the client's to size: a full-page screenshot is large.
const BROWSER_MESSAGE_BYTES: usize = 256 * 1024 * 1024;
/// How long after its last action an agent still counts as driving.
pub const DRIVING_QUIET: Duration = Duration::from_secs(30);

struct Peer {
    queue: SyncSender<Vec<u8>>,
    stream: UnixStream,
}

#[derive(Default)]
struct State {
    mux: Mux,
    peers: BTreeMap<ClientId, Peer>,
    /// Path of the file that exists while the agents are stopped, so a new holder stays stopped.
    marker: Option<PathBuf>,
}

/// What clients measure as the browser's memory: it shares its holder's group when that runs detached.
fn process_group(pid: u32) -> u32 {
    i32::try_from(pid)
        .ok()
        .and_then(Pid::from_raw)
        .and_then(|found| rustix::process::getpgid(Some(found)).ok())
        .map_or(pid, |group| group.as_raw_nonzero().get().unsigned_abs())
}

/// The clients of one holder. Clone it to ask about them while [`serve`] runs.
#[derive(Clone, Default)]
pub struct Hub(Arc<Mutex<State>>);

impl std::fmt::Debug for Hub {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("Hub")
    }
}

/// Where the holder's messages go, besides the clients.
#[derive(Clone)]
struct Lanes {
    browser: Sender<Vec<u8>>,
    acted: Sender<Action>,
}

impl Hub {
    /// `pid` is the browser's, told to a client that says hello.
    #[must_use]
    pub fn new(pid: u32) -> Self {
        Self(Arc::new(Mutex::new(State {
            mux: Mux::of(process_group(pid)),
            peers: BTreeMap::new(),
            marker: None,
        })))
    }

    /// Keeps Stop in the file at `marker`, across holders of one socket.
    #[must_use]
    pub fn remembering(self, marker: PathBuf) -> Self {
        let mut state = self.lock();

        if marker.exists() {
            // no client has joined, so nobody is told
            state.mux.set_stopped(true);
        }

        state.marker = Some(marker);
        drop(state);
        self
    }

    /// Whether a client that is not the user's is connected.
    #[must_use]
    pub fn agent_attached(&self) -> bool {
        self.lock().mux.agent_attached()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes one step of the router and hands its messages on, in order.
    fn route(&self, lanes: &Lanes, step: impl FnOnce(&mut Mux) -> Vec<Out>) {
        let mut state = self.lock();

        for out in step(&mut state.mux) {
            match out {
                Out::Browser(bytes) => lanes.browser.send(bytes).unwrap_or_default(),
                Out::Acted(action) => lanes.acted.send(action).unwrap_or_default(),
                Out::Stopped(stopped) => state.remember(stopped),
                Out::Client(id, bytes) => state.queue(id, bytes),
            }
        }
    }

    /// Needs no lane, so the thread that reports driving keeps none open.
    fn report(&self, step: impl FnOnce(&mut Mux) -> Vec<Out>) {
        let mut state = self.lock();

        for out in step(&mut state.mux) {
            if let Out::Client(id, bytes) = out {
                state.queue(id, bytes);
            }
        }
    }
}

impl State {
    fn remember(&self, stopped: bool) {
        let Some(marker) = &self.marker else {
            return;
        };

        // a marker that cannot be written still leaves this holder stopped
        if stopped {
            std::fs::write(marker, b"").unwrap_or_default();
        } else {
            std::fs::remove_file(marker).unwrap_or_default();
        }
    }

    fn queue(&mut self, id: ClientId, bytes: Vec<u8>) {
        let full = self
            .peers
            .get(&id)
            .is_some_and(|peer| peer.queue.try_send(bytes).is_err());

        if full && let Some(peer) = self.peers.remove(&id) {
            peer.stream.shutdown(Shutdown::Both).unwrap_or_default();
        }
    }
}

/// Relays between the browser and every client of `listener` until the browser's output ends.
///
/// `output` is what the browser writes and `input` what it reads. Each client talks to a browser session of its own (see `mux`).
pub fn serve<R, W>(listener: &UnixListener, output: R, input: W, hub: &Hub)
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    serve_for(listener, output, input, hub, DRIVING_QUIET);
}

fn serve_for<R, W>(listener: &UnixListener, output: R, input: W, hub: &Hub, quiet: Duration)
where
    R: Read + Send + 'static,
    W: Write + Send + 'static,
{
    // unbounded: a bounded send under the hub's lock would stall the browser's own output
    let (browser, to_browser) = mpsc::channel();
    let (acted, actions) = mpsc::channel();
    let lanes = Lanes { browser, acted };
    // closing `wake` ends the accept loop: the socket's path may by then be another holder's
    let Ok((woken, wake)) = UnixStream::pair() else {
        return;
    };

    thread::spawn(move || write_all_of(input, &to_browser));
    thread::spawn({
        let hub = hub.clone();

        move || report_driving(&hub, &actions, quiet)
    });

    let pump = thread::spawn({
        let (hub, lanes) = (hub.clone(), lanes.clone());

        move || {
            frames(output, BROWSER_MESSAGE_BYTES, |frame| {
                hub.route(&lanes, |mux| mux.browser_sent(&frame));
            });
            drop(wake);
        }
    });
    let mut writers: Vec<JoinHandle<()>> = Vec::new();
    let mut id: ClientId = 0;

    while awaits_client(listener, &woken) {
        let Ok((stream, _)) = listener.accept() else {
            continue;
        };

        id = id.saturating_add(1);
        writers.retain(|writer| !writer.is_finished());
        writers.extend(admit(hub, &lanes, id, stream));
    }

    // the pump has ended or is about to: its thread only reads the browser
    pump.join().unwrap_or_default();
    hub.lock().peers.clear();

    for writer in writers {
        writer.join().unwrap_or_default();
    }
}

/// Blocks until a client is waiting; false once the browser is gone.
fn awaits_client(listener: &UnixListener, woken: &UnixStream) -> bool {
    loop {
        let mut watched = [
            PollFd::new(listener, PollFlags::IN),
            PollFd::new(woken, PollFlags::IN),
        ];

        match poll(&mut watched, None) {
            Ok(_) => return watched[1].revents().is_empty(),
            Err(Errno::INTR) => {}
            Err(_) => return false,
        }
    }
}

/// Takes a new client on: the returned thread writes its messages until the last is out.
fn admit(hub: &Hub, lanes: &Lanes, id: ClientId, stream: UnixStream) -> Option<JoinHandle<()>> {
    let (writer, closer) = (stream.try_clone().ok()?, stream.try_clone().ok()?);

    writer
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .unwrap_or_default();

    let (queue, queued) = mpsc::sync_channel::<Vec<u8>>(BACKLOG);

    hub.lock().peers.insert(
        id,
        Peer {
            queue,
            stream: closer,
        },
    );

    let written = thread::spawn(move || {
        write_all_of(&writer, &queued);
        // every message is out: the client now reads the end
        writer.shutdown(Shutdown::Both).unwrap_or_default();
    });
    let (hub, lanes) = (hub.clone(), lanes.clone());

    hub.route(&lanes, |mux| vec![mux.join(id)]);
    thread::spawn(move || read_client(&hub, &lanes, id, stream));

    Some(written)
}

fn read_client(hub: &Hub, lanes: &Lanes, id: ClientId, stream: UnixStream) {
    frames(stream, MAX_MESSAGE_BYTES, |frame| {
        hub.route(lanes, |mux| mux.client_sent(id, &frame));
    });
    hub.route(lanes, |mux| mux.leave(id).into_iter().collect());
    hub.lock().peers.remove(&id);
}

fn write_all_of(mut to: impl Write, queued: &Receiver<Vec<u8>>) {
    for bytes in queued {
        if to.write_all(&bytes).and_then(|()| to.flush()).is_err() {
            return;
        }
    }
}

/// Tells the user's clients when an agent starts to act, moves to another page, or has been quiet for `quiet`.
fn report_driving(hub: &Hub, actions: &Receiver<Action>, quiet: Duration) {
    let started = Instant::now();

    while let Ok(mut action) = actions.recv() {
        let mut page = None;

        loop {
            // an action outside a page does not move the driven one
            page = action.target.take().or(page);
            action.target.clone_from(&page);

            let at = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);

            hub.report(|mux| mux.acted(action, at));

            match actions.recv_timeout(quiet) {
                Ok(next) => action = next,
                Err(_) => break,
            }
        }

        hub.report(Mux::quiet);
    }
}

/// Calls `each` with every NUL-framed message of `from` until it ends.
fn frames(mut from: impl Read, limit: usize, mut each: impl FnMut(Vec<u8>)) {
    let mut buffer = vec![0_u8; READ_BYTES];
    let mut framer = Framer::of(limit);

    while let Ok(read) = from.read(&mut buffer) {
        let Some(bytes) = buffer.get(..read).filter(|bytes| !bytes.is_empty()) else {
            return;
        };

        bytes
            .iter()
            .filter_map(|byte| framer.push(*byte))
            .for_each(&mut each);
    }
}

/// CDP requests that load a page: their `url` must be http(s) or `about:blank`.
///
/// So a client cannot open `file:` or `javascript:`; the address bar refuses them in `normalize_url`, which a CDP client skips.
const NAVIGATING: [&str; 2] = ["Page.navigate", "Target.createTarget"];

/// CDP requests that would carry another request past these rules, or hand the protocol to a page.
const BYPASSING: [&str; 2] = [
    "Target.sendMessageToTarget",
    "Target.exposeDevToolsProtocol",
];

/// CDP requests an agent's client may never send: they would end or crash the user's panel.
const REFUSED: [&str; 3] = ["Browser.close", "Browser.crash", "Browser.crashGpuProcess"];

/// CDP requests that name a path on the user's disk (files for an `<input type=file>`, where downloads land): answered with a CDP error, so a client cannot read or write past the file guard.
const PATH_METHODS: [&str; 4] = [
    "DOM.setFileInputFiles",
    "Page.setInterceptFileChooserDialog",
    "Page.setDownloadBehavior",
    "Browser.setDownloadBehavior",
];

#[derive(Debug)]
pub struct Shared<W>(Arc<Mutex<W>>);

impl<W> Clone for Shared<W> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<W> Shared<W> {
    #[must_use]
    pub fn new(inner: W) -> Self {
        Self(Arc::new(Mutex::new(inner)))
    }
}

impl<W: Write> Write for Shared<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(bytes)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .flush()
    }
}

pub(crate) enum Verdict {
    Pass,
    Answer(Vec<u8>),
    Drop,
}

fn web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();

    lower == "about:blank" || lower.starts_with("http://") || lower.starts_with("https://")
}

/// A reply in the session the request named, so the client can match it.
fn reply(request: &serde_json::Value, key: &str, value: serde_json::Value) -> Vec<u8> {
    let mut answer = serde_json::json!({ "id": request.get("id") });

    if let Some(map) = answer.as_object_mut() {
        map.insert(key.to_owned(), value);

        if let Some(session) = request.get("sessionId") {
            map.insert("sessionId".to_owned(), session.clone());
        }
    }

    let mut bytes = answer.to_string().into_bytes();

    bytes.push(0);

    bytes
}

pub(crate) fn refusal(request: &serde_json::Value, message: &str) -> Vec<u8> {
    reply(
        request,
        "error",
        serde_json::json!({"code": -32000, "message": message}),
    )
}

/// Anything but a JSON object with a string `method` is dropped, not forwarded.
pub(crate) fn judge(frame: &[u8]) -> Verdict {
    let Ok(request) = serde_json::from_slice::<serde_json::Value>(frame) else {
        return Verdict::Drop;
    };
    let Some(method) = request.get("method").and_then(serde_json::Value::as_str) else {
        return Verdict::Drop;
    };

    // the holder's own words are not a client's to pass on
    if method.starts_with("Overbridge.") {
        return Verdict::Drop;
    }

    if PATH_METHODS.contains(&method) {
        return Verdict::Answer(refusal(
            &request,
            "this method names a path on disk and is refused",
        ));
    }

    if BYPASSING.contains(&method) {
        return Verdict::Answer(refusal(&request, "this method is refused"));
    }

    if NAVIGATING.contains(&method)
        && request
            .pointer("/params/url")
            .is_some_and(|url| !url.as_str().is_some_and(web_url))
    {
        return Verdict::Answer(refusal(
            &request,
            "only http(s) and about:blank pages may be opened",
        ));
    }

    if REFUSED.contains(&method) {
        return Verdict::Answer(reply(&request, "result", serde_json::json!({})));
    }

    Verdict::Pass
}

/// Cuts a byte stream into NUL-framed messages, dropping one that grows past `limit` bytes.
struct Framer {
    frame: Vec<u8>,
    skipping: bool,
    limit: usize,
}

impl Framer {
    const fn of(limit: usize) -> Self {
        Self {
            frame: Vec::new(),
            skipping: false,
            limit,
        }
    }

    fn push(&mut self, byte: u8) -> Option<Vec<u8>> {
        if byte == 0 {
            let done = !self.skipping && !self.frame.is_empty();
            let frame = std::mem::take(&mut self.frame);

            self.skipping = false;

            return done.then_some(frame);
        }

        if self.frame.len() >= self.limit {
            self.skipping = true;
            self.frame.clear();
        }

        if !self.skipping {
            self.frame.push(byte);
        }

        None
    }
}

/// Passes the NUL-framed requests of `from` to `to_browser`, except those `judge` refuses or drops.
///
/// A refused request gets an empty result on `answers`; a frame over [`MAX_MESSAGE_BYTES`] is dropped whole. Returns when `from` ends or a write fails.
pub fn guard_requests<R: Read, W: Write, A: Write>(mut from: R, mut to_browser: W, mut answers: A) {
    let mut buffer = vec![0_u8; READ_BYTES];
    let mut framer = Framer::of(MAX_MESSAGE_BYTES);

    while let Ok(read) = from.read(&mut buffer) {
        let Some(bytes) = buffer.get(..read).filter(|bytes| !bytes.is_empty()) else {
            return;
        };

        for frame in bytes.iter().filter_map(|byte| framer.push(*byte)) {
            let sent = match judge(&frame) {
                Verdict::Drop => Ok(()),
                Verdict::Answer(answer) => {
                    answers.write_all(&answer).and_then(|()| answers.flush())
                }
                Verdict::Pass => to_browser
                    .write_all(&frame)
                    .and_then(|()| to_browser.write_all(&[0]))
                    .and_then(|()| to_browser.flush()),
            };

            if sent.is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("app", "ws1", Some("app@ws1.sock"))]
    #[case("app", "../ws", None)]
    #[case("a/b", "ws", None)]
    #[case("app", "", None)]
    fn the_socket_is_named_for_the_workspace_and_refuses_a_path(
        #[case] repo: &str,
        #[case] ws: &str,
        #[case] want: Option<&str>,
    ) {
        let found = socket_path(Path::new("/s"), repo, ws)
            .ok()
            .map(|path| path.display().to_string());

        assert_eq!(found, want.map(|name| format!("/s/{name}")));
    }

    #[test]
    fn a_request_that_would_close_the_browser_is_answered_and_not_sent() {
        let requests = b"{\"id\":1,\"method\":\"Page.enable\"}\0{\"id\":2,\"method\":\"Browser.close\"}\0{\"id\":3,\"method\":\"Browser.crash\"}\0";
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(requests.as_slice(), &mut sent, &mut answered);

        assert_eq!(
            String::from_utf8(sent).unwrap(),
            "{\"id\":1,\"method\":\"Page.enable\"}\0"
        );
        assert_eq!(
            String::from_utf8(answered).unwrap(),
            "{\"id\":2,\"result\":{}}\0{\"id\":3,\"result\":{}}\0"
        );
    }

    #[test]
    fn a_page_that_is_not_web_is_refused_and_a_web_page_goes_through() {
        let requests = b"{\"id\":1,\"method\":\"Page.navigate\",\"params\":{\"url\":\"file:///etc/passwd\"}}\0{\"id\":2,\"method\":\"Target.createTarget\",\"params\":{\"url\":\" javascript:alert(1)\"}}\0{\"id\":3,\"method\":\"Page.navigate\",\"params\":{\"url\":\"HTTP://localhost:3000/\"}}\0{\"id\":4,\"method\":\"Target.createTarget\",\"params\":{\"url\":\"about:blank\"}}\0";
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(requests.as_slice(), &mut sent, &mut answered);

        assert_eq!(
            String::from_utf8(sent).unwrap(),
            "{\"id\":3,\"method\":\"Page.navigate\",\"params\":{\"url\":\"HTTP://localhost:3000/\"}}\0{\"id\":4,\"method\":\"Target.createTarget\",\"params\":{\"url\":\"about:blank\"}}\0"
        );
        assert_eq!(
            String::from_utf8(answered).unwrap(),
            "{\"id\":1,\"error\":{\"code\":-32000,\"message\":\"only http(s) and about:blank pages may be opened\"}}\0{\"id\":2,\"error\":{\"code\":-32000,\"message\":\"only http(s) and about:blank pages may be opened\"}}\0"
        );
    }

    #[test]
    fn a_method_that_names_a_path_on_disk_is_refused() {
        let methods = [
            "DOM.setFileInputFiles",
            "Page.setInterceptFileChooserDialog",
            "Page.setDownloadBehavior",
            "Browser.setDownloadBehavior",
        ];
        let requests = methods
            .iter()
            .enumerate()
            .map(|(id, method)| {
                format!("{{\"id\":{id},\"method\":\"{method}\",\"params\":{{}}}}\0")
            })
            .collect::<Vec<_>>()
            .concat();
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(requests.as_bytes(), &mut sent, &mut answered);

        let want = (0..methods.len())
            .map(|id| format!("{{\"id\":{id},\"error\":{{\"code\":-32000,\"message\":\"this method names a path on disk and is refused\"}}}}\0"))
            .collect::<Vec<_>>()
            .concat();

        assert_eq!(sent, Vec::<u8>::new());
        assert_eq!(String::from_utf8(answered).unwrap(), want);
    }

    #[test]
    fn an_oversized_request_is_dropped_and_the_next_one_goes_through() {
        let mut requests = vec![b'x'; MAX_MESSAGE_BYTES + 10];

        requests.extend_from_slice(b"\0{\"id\":1,\"method\":\"Page.enable\"}\0");
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(requests.as_slice(), &mut sent, &mut answered);

        assert_eq!(
            String::from_utf8(sent).unwrap(),
            "{\"id\":1,\"method\":\"Page.enable\"}\0"
        );
        assert_eq!(answered.len(), 0);
    }

    #[rstest]
    #[case::a_request_wrapped_past_the_rules("Target.sendMessageToTarget")]
    #[case::the_pipe_handed_to_a_page("Target.exposeDevToolsProtocol")]
    fn a_method_that_gets_past_the_rules_is_refused(#[case] method: &str) {
        let request = format!("{{\"id\":1,\"method\":\"{method}\",\"params\":{{}}}}\0");
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(request.as_bytes(), &mut sent, &mut answered);

        assert_eq!(sent, Vec::<u8>::new());
        assert!(String::from_utf8(answered).unwrap().contains("\"error\""));
    }

    #[test]
    fn an_agent_cannot_claim_to_be_the_user() {
        let request = b"{\"method\":\"Overbridge.hello\",\"params\":{\"role\":\"user\"}}\0";
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(request.as_slice(), &mut sent, &mut answered);

        assert_eq!(sent, Vec::<u8>::new());
    }

    #[test]
    fn a_folder_others_can_write_in_is_not_connected_to() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app@ws1.sock");
        let _listener = bind(&path).unwrap();
        let open = std::fs::Permissions::from_mode(0o777);

        std::fs::set_permissions(root.path(), open).unwrap();

        assert_eq!(
            connect(&path).map(drop).map_err(|error| error.kind()),
            Err(std::io::ErrorKind::PermissionDenied)
        );
    }

    #[test]
    fn the_socket_and_its_folder_are_private() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cdp").join("app@ws1.sock");
        let _listener = bind(&path).unwrap();
        let mode = |file: &Path| std::fs::metadata(file).unwrap().permissions().mode() & 0o777;

        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }

    /// Gives every client a browser session and answers each request in its session, with the method as the result.
    fn browser(reads: UnixStream, mut writes: UnixStream) {
        frames(reads, MAX_MESSAGE_BYTES, |frame| {
            let request: serde_json::Value = serde_json::from_slice(&frame).unwrap();
            let id = &request["id"];
            let answer = if request["method"] == "Target.attachToBrowserTarget" {
                serde_json::json!({"id": id, "result": {"sessionId": format!("S{id}")}})
            } else {
                serde_json::json!({"id": id, "result": request["method"], "sessionId": request["sessionId"]})
            };

            writes
                .write_all(format!("{answer}\0").as_bytes())
                .unwrap_or_default();
        });
    }

    fn ask(client: &mut UnixStream, request: &str) {
        client.write_all(format!("{request}\0").as_bytes()).unwrap();
    }

    fn hear(client: &mut UnixStream) -> String {
        let mut bytes = Vec::new();
        let mut byte = [0_u8; 1];

        loop {
            client.read_exact(&mut byte).unwrap();

            if byte[0] == 0 {
                return String::from_utf8(bytes).unwrap();
            }

            bytes.push(byte[0]);
        }
    }

    #[test]
    fn two_clients_work_at_once_and_the_user_hears_that_the_agent_drives() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app@ws1.sock");
        let listener = bind(&path).unwrap();
        let (browser_reads, to_browser) = UnixStream::pair().unwrap();
        let (from_browser, browser_writes) = UnixStream::pair().unwrap();
        let stop = browser_writes.try_clone().unwrap();
        let hub = Hub::new(u32::MAX - 1);
        let shared = hub.clone();
        let relay = thread::spawn(move || {
            serve_for(
                &listener,
                from_browser,
                to_browser,
                &shared,
                Duration::from_millis(100),
            );
        });
        thread::spawn(move || browser(browser_reads, browser_writes));
        let connect = || {
            let client = UnixStream::connect(&path).unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            client
        };
        let mut user = connect();

        ask(
            &mut user,
            r#"{"method":"Overbridge.hello","params":{"role":"user"}}"#,
        );
        let hello = hear(&mut user);
        let mut agent = connect();
        ask(&mut agent, r#"{"id":1,"method":"Runtime.evaluate"}"#);
        ask(&mut user, r#"{"id":1,"method":"Page.enable"}"#);
        let answered = hear(&mut agent);
        let mut told = [hear(&mut user), hear(&mut user), hear(&mut user)];
        told.sort();

        assert_eq!(
            hello,
            r#"{"method":"Overbridge.hello","params":{"pid":4294967294,"driving":false,"stopped":false,"targetId":null,"steps":[],"count":0}}"#
        );
        assert_eq!(answered, r#"{"id":1,"result":"Runtime.evaluate"}"#);
        assert_eq!(
            told,
            [
                r#"{"id":1,"result":"Page.enable"}"#,
                r#"{"method":"Overbridge.driving","params":{"driving":false,"stopped":false,"targetId":null,"steps":[{"what":"Read the page","ms":null}],"count":1}}"#,
                r#"{"method":"Overbridge.driving","params":{"driving":true,"stopped":false,"targetId":null,"steps":[{"what":"Read the page","ms":null}],"count":1}}"#,
            ]
        );
        assert!(hub.agent_attached());

        // the browser exits: its output ends, and the relay returns
        stop.shutdown(Shutdown::Both).unwrap();
        relay.join().unwrap();
    }

    #[test]
    fn a_request_the_holder_cannot_read_goes_nowhere() {
        let requests = b"not json\0{\"id\":3}\0{\"id\":4,\"method\":\"Page.enable\"}\0".to_vec();
        let (mut sent, mut answered) = (Vec::new(), Vec::new());

        guard_requests(requests.as_slice(), &mut sent, &mut answered);

        assert_eq!(sent, b"{\"id\":4,\"method\":\"Page.enable\"}\0".to_vec());
        assert_eq!(answered, Vec::<u8>::new());
    }
}
