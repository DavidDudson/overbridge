//! The browser's debugging pipe, shared with one client at a time over a unix socket.
//!
//! Chromium's `--remote-debugging-pipe` has one pair of ends, held by the process that started it. [`serve`] keeps them
//! and relays the `NUL`-framed CDP bytes to whoever connects to the workspace's socket, so an agent's `DevTools` client
//! reaches that workspace's browser and no other. The socket sits in a folder only its owner can enter and is itself 0600.

use std::io::{Read, Write};
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;

use crate::cdp::MAX_MESSAGE_BYTES;
use crate::launch::{BROWSER_TMPDIR, NameError, plain};

const READ_BYTES: usize = 64 * 1024;
const WRITE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// The folder of the sockets: short, because a unix socket's path is capped near 100 bytes, and private to `uid`.
#[must_use]
pub fn socket_dir(uid: u32) -> PathBuf {
    Path::new(BROWSER_TMPDIR).join(format!("overbridge-cdp-{uid}"))
}

/// [`socket_dir`] for the user running this process.
#[must_use]
pub fn user_socket_dir() -> PathBuf {
    socket_dir(rustix::process::getuid().as_raw())
}

/// The socket of one workspace's browser. `@` is no part of a plain name, so two pairs never share a path.
///
/// # Errors
///
/// A repo or workspace name that is not a plain name.
pub fn socket_path(dir: &Path, repo: &str, workspace: &str) -> Result<PathBuf, NameError> {
    plain("repo", repo)?;
    plain("workspace", workspace)?;

    Ok(dir.join(format!("{repo}@{workspace}.sock")))
}

/// Listens on `path`, replacing a stale socket: its folder is made 0700 and the socket 0600.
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
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }

    if path.exists() {
        std::fs::remove_file(path)?;
    }

    let listener = UnixListener::bind(path)?;

    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;

    Ok(listener)
}

type Client = Arc<Mutex<Option<UnixStream>>>;

/// Relays between the browser and the clients of `listener`, one at a time.
///
/// `output` is what the browser writes and `input` what it reads. What it writes while nobody is connected is dropped.
/// Returns when the browser's output ends.
pub fn serve<R, W>(listener: &UnixListener, mut output: R, mut input: W)
where
    R: Read + Send + 'static,
    W: Write,
{
    let client: Client = Arc::new(Mutex::new(None));
    let address = listener.local_addr().ok();
    let done = Arc::new(AtomicBool::new(false));
    let pump = {
        let client = Arc::clone(&client);
        let done = Arc::clone(&done);
        let wake = address.and_then(|found| found.as_pathname().map(Path::to_path_buf));

        thread::spawn(move || {
            relay_out(&mut output, &client);
            done.store(true, Ordering::SeqCst);

            // a client still connected must not keep the relay alive once the browser is gone
            let last = client.lock().unwrap_or_else(PoisonError::into_inner).take();

            if let Some(stream) = last {
                stream
                    .shutdown(std::net::Shutdown::Both)
                    .unwrap_or_default();
            }

            if let Some(path) = wake {
                // accept() is blocked: a connection of our own lets the loop see that the browser is gone
                drop(UnixStream::connect(path));
            }
        })
    };

    for stream in listener.incoming() {
        if done.load(Ordering::SeqCst) {
            break;
        }

        let Ok(stream) = stream else { continue };
        let Ok(writer) = stream.try_clone() else {
            continue;
        };

        // a client that stops reading must not stall the browser's output for the next one
        writer
            .set_write_timeout(Some(WRITE_TIMEOUT))
            .unwrap_or_default();
        *client.lock().unwrap_or_else(PoisonError::into_inner) = Some(writer);
        guard_requests(stream, &mut input, ToClient(Arc::clone(&client)));
        *client.lock().unwrap_or_else(PoisonError::into_inner) = None;

        if done.load(Ordering::SeqCst) {
            break;
        }
    }

    // the pump has ended or is about to: its thread only reads the browser
    pump.join().unwrap_or_default();
}

fn relay_out<R: Read>(output: &mut R, client: &Client) {
    let mut buffer = vec![0_u8; READ_BYTES];

    while let Ok(read) = output.read(&mut buffer) {
        let Some(bytes) = buffer.get(..read).filter(|bytes| !bytes.is_empty()) else {
            return;
        };
        let mut slot = client.lock().unwrap_or_else(PoisonError::into_inner);
        let failed = slot
            .as_mut()
            .is_some_and(|stream| stream.write_all(bytes).is_err());

        if failed {
            *slot = None;
        }
    }
}

/// Writes to whichever client is connected now.
struct ToClient(Client);

impl Write for ToClient {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        slot.as_mut()
            .map_or(Ok(bytes.len()), |stream| stream.write(bytes))
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);

        slot.as_mut().map_or(Ok(()), Write::flush)
    }
}

/// CDP requests that load a page: their `url` must be http(s) or `about:blank`, so a client cannot open `file:` or `javascript:` (the address bar refuses them in `normalize_url`, which a CDP client skips).
const NAVIGATING: [&str; 2] = ["Page.navigate", "Target.createTarget"];

/// CDP requests an agent's client may never send: they would end or crash the user's panel.
const REFUSED: [&str; 3] = ["Browser.close", "Browser.crash", "Browser.crashGpuProcess"];

/// CDP requests that name a path on the user's disk (files for an `<input type=file>`, where downloads land): answered with a CDP error, so a client cannot read or write past the file guard.
const PATH_METHODS: [&str; 4] = [
    "DOM.setFileInputFiles",
    "Page.setInterceptFileChooserDialog",
    "Page.setDownloadBehavior",
    "Browser.setDownloadBehavior",
];

/// One writer shared by the threads that answer on it.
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

/// What to do with one request.
enum Verdict {
    Pass,
    Answer(Vec<u8>),
    Drop,
}

/// A request that is not a JSON object with a string `method` is dropped: the holder does not forward what it cannot read.
/// Whether `url` is a page the panel may load.
fn web_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();

    lower == "about:blank" || lower.starts_with("http://") || lower.starts_with("https://")
}

fn judge(frame: &[u8]) -> Verdict {
    let Ok(request) = serde_json::from_slice::<serde_json::Value>(frame) else {
        return Verdict::Drop;
    };
    let Some(method) = request.get("method").and_then(serde_json::Value::as_str) else {
        return Verdict::Drop;
    };

    if PATH_METHODS.contains(&method) {
        let mut answer = serde_json::json!({
            "id": request.get("id"),
            "error": {"code": -32000, "message": "this method names a path on disk and is refused"},
        })
        .to_string()
        .into_bytes();

        answer.push(0);

        return Verdict::Answer(answer);
    }

    if NAVIGATING.contains(&method) {
        let url = request.pointer("/params/url");

        if url.is_some_and(|url| !url.as_str().is_some_and(web_url)) {
            let mut answer = serde_json::json!({
                "id": request.get("id"),
                "error": {"code": -32000, "message": "only http(s) and about:blank pages may be opened"},
            })
            .to_string()
            .into_bytes();

            answer.push(0);

            return Verdict::Answer(answer);
        }
    }

    if !REFUSED.contains(&method) {
        return Verdict::Pass;
    }

    let mut answer = serde_json::json!({ "id": request.get("id"), "result": {} })
        .to_string()
        .into_bytes();

    answer.push(0);

    Verdict::Answer(answer)
}

/// Cuts a byte stream into NUL-framed messages, dropping one that grows past [`MAX_MESSAGE_BYTES`].
#[derive(Default)]
struct Framer {
    frame: Vec<u8>,
    skipping: bool,
}

impl Framer {
    /// Takes in one byte; the message it completes, if any.
    fn push(&mut self, byte: u8) -> Option<Vec<u8>> {
        if byte == 0 {
            let done = !self.skipping && !self.frame.is_empty();
            let frame = std::mem::take(&mut self.frame);

            self.skipping = false;

            return done.then_some(frame);
        }

        if self.frame.len() >= MAX_MESSAGE_BYTES {
            self.skipping = true;
            self.frame.clear();
        }

        if !self.skipping {
            self.frame.push(byte);
        }

        None
    }
}

/// Passes the NUL-framed requests of `from` to `to_browser`, except the ones in `REFUSED`.
///
/// A refused request gets an empty result on `answers` instead, and a frame over [`MAX_MESSAGE_BYTES`] is dropped
/// whole. Returns when `from` ends or a write fails.
pub fn guard_requests<R: Read, W: Write, A: Write>(mut from: R, mut to_browser: W, mut answers: A) {
    let mut buffer = vec![0_u8; READ_BYTES];
    let mut framer = Framer::default();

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

    #[test]
    fn the_socket_and_its_folder_are_private() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("cdp").join("app@ws1.sock");
        let _listener = bind(&path).unwrap();
        let mode = |file: &Path| std::fs::metadata(file).unwrap().permissions().mode() & 0o777;

        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(path.parent().unwrap()), 0o700);
    }

    #[test]
    fn a_client_talks_to_the_browser_and_the_next_client_takes_over() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("app@ws1.sock");
        let listener = bind(&path).unwrap();
        // the stand-in browser: reads what the relay writes into `to_browser`, answers on `from_browser`
        let (browser_reads, to_browser) = UnixStream::pair().unwrap();
        let (from_browser, browser_writes) = UnixStream::pair().unwrap();
        let relay = thread::spawn(move || serve(&listener, browser_writes, to_browser));
        let mut reads = browser_reads;
        let mut writes = from_browser;

        for round in [
            b"{\"id\":1,\"method\":\"a\"}\0".as_slice(),
            b"{\"id\":2,\"method\":\"a\"}\0".as_slice(),
        ] {
            let mut client = UnixStream::connect(&path).unwrap();
            let mut got = vec![0_u8; round.len()];

            client.write_all(round).unwrap();
            reads.read_exact(&mut got).unwrap();
            assert_eq!(got, round);

            writes.write_all(b"{\"id\":9}\0").unwrap();
            let mut answer = [0_u8; 9];
            client.read_exact(&mut answer).unwrap();
            assert_eq!(&answer, b"{\"id\":9}\0");
        }

        // the browser exits: its output ends, and the relay returns
        drop(writes);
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
