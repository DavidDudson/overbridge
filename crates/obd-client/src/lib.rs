//! The client half of the overbridge server, for the Rust hook and CLI. The hook runs on every
//! tool call, so this is blocking, with no async runtime. Every failure to reach the server is
//! `None`/`false`, so the caller falls back to its own local path.

// Tier-2 lints, denied crate by crate as each reaches zero hits (see `[workspace.lints]`).
#![deny(clippy::as_conversions, clippy::wildcard_enum_match_arm)]

mod action;
mod http;
mod server_cmd;

pub use action::{Sent, forwarding_allowed, human_token, send_action, send_human_action};

pub use server_cmd::{
    ROUTES as SERVER_ROUTES, Refusal, replace_older, serve, server, sidebar_duties,
};

pub use http::encode_component;

use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ob_daemon_proto::files::{meta_dir, socket_path};
use ob_daemon_proto::handshake::BuildId;

pub use ob_daemon_proto::handshake::Relation;
pub use ob_daemon_proto::wire::HISTORY_ROUTE;
pub use ob_daemon_proto::wire::START_LOCK;
pub use ob_daemon_proto::wire::{BUILD_HEADER, Reply, VERSION_HEADER};

mod hello;
pub use hello::{Handshake, Hello};

/// Calling process start (ms since epoch); older servers read it to decide who may replace them.
pub(crate) const CLIENT_START_HEADER: &str = "x-overbridge-client-start";
/// The default timeout of a call.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_millis(500);

/// Who is calling, and where the server is.
#[derive(Debug, Clone)]
pub struct Client {
    pub root: PathBuf,
    pub uid: u32,
    pub runtime_dir: PathBuf,
    pub id: BuildId,
    /// When this process started, ms since epoch.
    pub started_ms: u64,
    /// `OVERBRIDGE_NO_SERVER` set: never call, never start.
    pub disabled: bool,
    /// argv that starts the server detached: the self command plus `serve`.
    pub serve_cmd: Vec<String>,
}

/// Options of one call.
#[derive(Debug, Clone, Default)]
pub struct CallOptions {
    /// None uses `DEFAULT_TIMEOUT`.
    pub timeout: Option<Duration>,
    /// A JSON request body.
    pub body: Option<String>,
}

impl Client {
    /// `$OVERBRIDGE_NO_SERVER` non-empty disables the client; `started_ms` is now, since a hook lives for one call.
    #[must_use]
    pub fn from_env(
        env: impl Fn(&str) -> Option<String>,
        uid: u32,
        tmp: &Path,
        serve_cmd: Vec<String>,
        now: SystemTime,
    ) -> Self {
        let root = env("OVERBRIDGE_ROOT").map_or_else(
            || PathBuf::from(env("HOME").unwrap_or_default()).join("workspaces"),
            PathBuf::from,
        );
        let root = fs::canonicalize(&root).unwrap_or(root);
        Self {
            root,
            uid,
            runtime_dir: env("XDG_RUNTIME_DIR")
                .filter(|item| !item.is_empty())
                .map_or_else(|| tmp.to_path_buf(), PathBuf::from),
            id: ob_daemon_proto::handshake::resolve_id(
                env("OVERBRIDGE_VERSION").as_deref(),
                env("OVERBRIDGE_BUILD_TIME").as_deref(),
            ),
            started_ms: ms_since_epoch(now),
            disabled: env("OVERBRIDGE_NO_SERVER").is_some_and(|value| !value.is_empty()),
            serve_cmd,
        }
    }

    #[must_use]
    pub fn sock(&self) -> PathBuf {
        socket_path(&self.root, "server", self.uid, &self.runtime_dir)
    }

    /// The identity headers every call sends.
    #[must_use]
    pub fn headers(&self) -> Vec<(&'static str, String)> {
        let mut handle = vec![
            (VERSION_HEADER, self.id.version.clone()),
            (CLIENT_START_HEADER, self.started_ms.to_string()),
        ];
        if let Some(build) = self.id.build_time {
            handle.push((BUILD_HEADER, build.to_string()));
        }
        handle
    }

    /// One HTTP call over the server's socket. `None` when nothing answers (no socket, refused, timed out, disabled).
    #[must_use]
    pub fn call(&self, method: &str, path: &str, opts: &CallOptions) -> Option<Reply> {
        self.call_on(&self.sock(), method, path, opts)
    }

    /// `call` on a given socket.
    #[must_use]
    pub fn call_on(
        &self,
        sock: &Path,
        method: &str,
        path: &str,
        opts: &CallOptions,
    ) -> Option<Reply> {
        if self.disabled {
            return None;
        }
        http::request(
            sock,
            &http::Call {
                method,
                path,
                headers: &self.headers(),
                body: opts.body.as_deref(),
            },
            opts.timeout.unwrap_or(DEFAULT_TIMEOUT),
        )
    }

    /// `GET /v1/hello`: none when no server answers or it predates the handshake.
    #[must_use]
    pub fn hello(&self) -> Option<Hello> {
        let reply = self.call(
            "GET",
            ob_daemon_proto::wire::HELLO,
            &CallOptions {
                timeout: Some(Duration::from_millis(500)),
                body: None,
            },
        )?;
        (reply.status == 200)
            .then(|| Hello::parse(&reply.body))
            .flatten()
    }

    /// Read the hello and judge it against this client's build.
    #[must_use]
    pub fn handshake(&self) -> Handshake {
        self.hello().map_or(Handshake::NoHello, |hello| {
            Handshake::judge(&self.id, hello)
        })
    }

    /// Whether a start was attempted within `START_LOCK`; if not, records one now.
    #[must_use]
    pub fn claim_start(&self, now: SystemTime) -> bool {
        let file = meta_dir(&self.root).join("server.start");
        if let Ok(modified) = fs::metadata(&file).and_then(|entry| entry.modified())
            && now
                .duration_since(modified)
                .is_ok_and(|age| age < START_LOCK)
        {
            return false;
        }
        let touch = || -> io::Result<()> {
            fs::create_dir_all(meta_dir(&self.root))?;
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(&file)?
                .set_modified(now)
        };
        touch().is_ok()
    }

    /// Start the server detached with `spawn`, at most once per `START_LOCK` across every client. The check and the claim
    /// are two steps, so clients racing on a stale throttle can each start one; a second server exits on the pid file.
    pub fn start_server(
        &self,
        spawn: impl FnOnce(&[String]) -> io::Result<()>,
        now: SystemTime,
    ) -> bool {
        if self.disabled || self.serve_cmd.is_empty() || !self.claim_start(now) {
            return false;
        }
        spawn(&self.serve_cmd)
            .inspect_err(|err| {
                let cmd = self.serve_cmd.join(" ");
                note_start_error(&meta_dir(&self.root), &format!("{cmd}: {err}"));
            })
            .is_ok()
    }

    /// Ask whether the server runs the merged-PR sweep (`GET /sweep`), the request a sidebar sends so the server stays up while one is
    /// open. A server that does not answer is started, at most once per `START_LOCK`. True only for a 200.
    pub fn owns_sweep(&self, timeout: Duration) -> bool {
        self.owns_sweep_with(timeout, spawn_detached)
    }

    /// `owns_sweep` with the way a server is started given, so a test can bring its own.
    fn owns_sweep_with(
        &self,
        timeout: Duration,
        spawn: impl FnOnce(&[String]) -> io::Result<()>,
    ) -> bool {
        let reply = self.call(
            "GET",
            "/sweep",
            &CallOptions {
                timeout: Some(timeout),
                body: None,
            },
        );
        if reply.is_none() {
            let _started = self.start_server(spawn, SystemTime::now());
        }
        reply.is_some_and(|result| result.status == 200)
    }

    /// Ask the server to refresh `ws`'s top cache; it answers 202 at once and refreshes behind the reply. False when no
    /// server took the request (none answered, and one is being started; or it refused), so the hook refreshes on its own.
    pub fn notify_refresh(&self, ws: &str, opts: &NotifyOptions) -> bool {
        self.notify_refresh_with(ws, opts, spawn_detached)
    }

    /// `notify_refresh` with the way a server is started given, so a caller can bring its own.
    pub fn notify_refresh_with(
        &self,
        ws: &str,
        opts: &NotifyOptions,
        spawn: impl FnOnce(&[String]) -> io::Result<()>,
    ) -> bool {
        let path = format!("/refresh/top/{}?async=1", encode_component(ws));
        let call = CallOptions {
            timeout: Some(opts.timeout.unwrap_or(DEFAULT_TIMEOUT)),
            body: None,
        };
        let reply = opts.sock.as_ref().map_or_else(
            || self.call("POST", &path, &call),
            |sock| self.call_on(sock, "POST", &path, &call),
        );
        if reply.is_none() && opts.start {
            let _started = self.start_server(spawn, SystemTime::now());
        }
        reply.is_some_and(|result| result.status == 202)
    }
}

/// Options of `notify_refresh`.
#[derive(Debug, Clone)]
pub struct NotifyOptions {
    pub sock: Option<PathBuf>,
    pub timeout: Option<Duration>,
    /// Start the server when none answers.
    pub start: bool,
}

impl Default for NotifyOptions {
    fn default() -> Self {
        Self {
            sock: None,
            timeout: None,
            start: true,
        }
    }
}

fn ms_since_epoch(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |item| {
        u64::try_from(item.as_millis()).unwrap_or(u64::MAX)
    })
}

/// Run `cmd` detached: own process group, no stdio, no workspace name (so the CPU priority pass never counts the
/// server as that workspace's), from the home directory.
pub(crate) fn spawn_detached(cmd: &[String]) -> io::Result<()> {
    use std::os::unix::process::CommandExt as _;

    let (program, args) = cmd
        .split_first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "empty command"))?;
    let mut item = Command::new(program);
    item.args(args)
        .env("OVERBRIDGE_NAME", "")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    if let Some(home) = std::env::var_os("HOME") {
        item.current_dir(home);
    }
    let mut child = item.spawn()?;
    // reaped when it exits, so a long-lived caller never collects zombies; a hook ends before it matters
    std::thread::spawn(move || {
        let _status = child.wait().is_ok();
    });
    Ok(())
}

/// Where a failed server start leaves why: a detached start has no stderr, and `server status` shows it.
const START_ERROR_FILE: &str = "server.start-error";

/// Keep why the last start failed. A view: a failed write is dropped.
pub(crate) fn note_start_error(meta: &Path, why: &str) {
    let _written = fs::write(meta.join(START_ERROR_FILE), why).is_ok();
}

pub(crate) fn clear_start_error(meta: &Path) {
    let _removed = fs::remove_file(meta.join(START_ERROR_FILE)).is_ok();
}

/// Why the last start failed, when one did.
pub(crate) fn start_error(meta: &Path) -> Option<String> {
    fs::read_to_string(meta.join(START_ERROR_FILE))
        .ok()
        .map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixListener;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new()
            .prefix("oc")
            .tempdir_in("/tmp")
            .unwrap()
    }

    fn client(root: &Path, disabled: bool) -> Client {
        Client {
            root: root.to_path_buf(),
            uid: 1000,
            runtime_dir: root.to_path_buf(),
            id: BuildId {
                version: "v1.54.0".to_owned(),
                build_time: Some(1000.0),
            },
            started_ms: 1_700_000_000_000,
            disabled,
            serve_cmd: vec!["overbridge".to_owned(), "serve".to_owned()],
        }
    }

    /// True once `got` holds a whole request: the head, and as many body bytes as its content-length says.
    fn request_complete(got: &[u8]) -> bool {
        let text = String::from_utf8_lossy(got);
        let Some((head, body)) = text.split_once("\r\n\r\n") else {
            return false;
        };
        let want = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length: "))
            .and_then(|digits| digits.parse::<usize>().ok())
            .unwrap_or(0);
        body.len() >= want
    }

    /// Append one read from `text` to `got`; false at end of stream.
    fn read_more(text: &mut impl io::Read, buf: &mut [u8], got: &mut Vec<u8>) -> bool {
        let count = text.read(buf).unwrap();
        got.extend_from_slice(&buf[..count]);
        count > 0
    }

    /// Serve one connection with `reply`, recording the request text it read; a `None` reply reads and never answers.
    fn fake_server(
        sock: &Path,
        reply: Option<&'static str>,
    ) -> (JoinHandle<()>, Arc<Mutex<String>>) {
        fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(sock).unwrap();
        let seen = Arc::new(Mutex::new(String::new()));
        let log = Arc::clone(&seen);
        let time = std::thread::spawn(move || {
            let (mut text, _) = listener.accept().unwrap();
            let mut buf = [0_u8; 4096];
            // the client writes the head and the body apart: read until both are in, or a reply would race the body
            let mut got = Vec::new();
            while !request_complete(&got) && read_more(&mut text, &mut buf, &mut got) {}
            *log.lock().unwrap() = String::from_utf8_lossy(&got).into_owned();
            match reply {
                Some(result) => text.write_all(result.as_bytes()).unwrap(),
                None => {
                    // hold the connection open until the client gives up
                    let _gone = text.read(&mut buf).is_ok();
                }
            }
        });
        (time, seen)
    }

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH.checked_add(Duration::from_secs(secs)).unwrap()
    }

    #[test]
    fn a_call_sends_the_identity_headers_and_returns_the_reply() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let (time, seen) = fake_server(
            &item.sock(),
            Some("HTTP/1.1 202 Accepted\r\ncontent-length: 2\r\n\r\nok"),
        );
        assert_eq!(
            item.call("POST", "/refresh/top/w1?async=1", &CallOptions::default()),
            Some(Reply {
                status: 202,
                body: "ok".to_owned()
            })
        );
        time.join().unwrap();
        assert_eq!(
            *seen.lock().unwrap(),
            "POST /refresh/top/w1?async=1 HTTP/1.1\r\nhost: overbridge\r\nconnection: close\r\nx-overbridge-version: v1.54.0\r\nx-overbridge-client-start: 1700000000000\r\nx-overbridge-build: 1000\r\n\r\n"
        );
    }

    #[test]
    fn a_build_without_a_build_time_sends_no_build_header() {
        let tmp = short_tmp();
        let mut item = client(tmp.path(), false);
        item.id.build_time = None;
        assert_eq!(
            item.headers(),
            vec![
                (VERSION_HEADER, "v1.54.0".to_owned()),
                (CLIENT_START_HEADER, "1700000000000".to_owned())
            ]
        );
    }

    #[test]
    fn a_body_goes_with_its_length() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let (time, seen) = fake_server(&item.sock(), Some("HTTP/1.1 200 OK\r\n\r\n"));
        let entry = CallOptions {
            timeout: None,
            body: Some("{\"key\":\"a\"}".to_owned()),
        };
        assert!(item.call("POST", "/refresh/top/w1", &entry).is_some());
        time.join().unwrap();
        assert!(seen.lock().unwrap().ends_with(
            "content-type: application/json\r\ncontent-length: 11\r\n\r\n{\"key\":\"a\"}"
        ));
    }

    #[test]
    fn a_server_that_never_answers_is_none_within_the_deadline() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let (tick, _seen) = fake_server(&item.sock(), None);
        let entry = CallOptions {
            timeout: Some(Duration::from_millis(50)),
            body: None,
        };
        let began = std::time::Instant::now();
        assert_eq!(item.call("GET", "/status", &entry), None);
        // the bound is generous (a loaded machine), the point is that it is a bound and not the server's
        assert!(began.elapsed() < Duration::from_secs(2));
        tick.join().unwrap();
    }

    #[test]
    fn a_disabled_client_never_connects() {
        let tmp = short_tmp();
        let item = client(tmp.path(), true);
        let listener = {
            fs::create_dir_all(item.sock().parent().unwrap()).unwrap();
            UnixListener::bind(item.sock()).unwrap()
        };
        listener.set_nonblocking(true).unwrap();
        assert_eq!(item.call("GET", "/status", &CallOptions::default()), None);
        assert!(listener.accept().is_err(), "no connection was made");
        assert!(!item.notify_refresh("w1", &NotifyOptions::default()));
        assert!(!item.start_server(|_| Ok(()), at(1000)));
    }

    // (reply, expected)
    #[rstest]
    #[case("HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n", true)]
    #[case("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n", false)]
    #[case("HTTP/1.1 409 Conflict\r\ncontent-length: 0\r\n\r\n", false)]
    #[case("HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n", false)]
    fn notify_refresh_is_true_only_for_a_202(#[case] reply: &'static str, #[case] want: bool) {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let (time, seen) = fake_server(&item.sock(), Some(reply));
        assert_eq!(
            item.notify_refresh(
                "my ws",
                &NotifyOptions {
                    start: false,
                    ..NotifyOptions::default()
                }
            ),
            want
        );
        time.join().unwrap();
        assert!(
            seen.lock()
                .unwrap()
                .starts_with("POST /refresh/top/my%20ws?async=1 HTTP/1.1")
        );
    }

    #[test]
    fn with_the_server_down_notify_is_false_and_a_start_is_not_attempted_when_told_not_to() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        assert!(!item.notify_refresh(
            "w1",
            &NotifyOptions {
                start: false,
                ..NotifyOptions::default()
            }
        ));
        assert!(!meta_dir(tmp.path()).join("server.start").exists());
    }

    #[test]
    fn starts_are_throttled_to_one_per_thirty_seconds_across_clients() {
        let tmp = short_tmp();
        let left = client(tmp.path(), false);
        let right = client(tmp.path(), false);
        let started = Mutex::new(Vec::<Vec<String>>::new());
        let spawn = |cmd: &[String]| {
            started.lock().unwrap().push(cmd.to_vec());
            Ok(())
        };
        assert!(left.start_server(spawn, at(1_000)));
        assert!(!right.start_server(spawn, at(1_029)));
        assert!(right.start_server(spawn, at(1_030)));
        assert_eq!(
            *started.lock().unwrap(),
            vec![vec!["overbridge".to_owned(), "serve".to_owned()]; 2]
        );
    }

    #[test]
    fn a_failed_spawn_is_false_but_still_spends_the_throttle() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        assert!(!item.start_server(|_| Err(io::Error::other("no such program")), at(1_000)));
        assert!(!item.claim_start(at(1_001)));
        assert_eq!(
            start_error(&meta_dir(&item.root)),
            Some("overbridge serve: no such program".to_owned())
        );
    }

    // (reply, wants a start)
    #[rstest]
    #[case(None, true)]
    #[case(Some("HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\n\r\n"), false)]
    #[case(Some("HTTP/1.1 409 Conflict\r\ncontent-length: 0\r\n\r\n"), false)]
    #[case(
        Some("HTTP/1.1 503 Service Unavailable\r\ncontent-length: 0\r\n\r\n"),
        false
    )]
    fn a_server_is_started_only_when_none_answers(
        #[case] reply: Option<&'static str>,
        #[case] starts: bool,
    ) {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let server = reply.map(|result| fake_server(&item.sock(), Some(result)));
        let started = Mutex::new(Vec::<Vec<String>>::new());
        item.notify_refresh_with("w1", &NotifyOptions::default(), |cmd| {
            started.lock().unwrap().push(cmd.to_vec());
            Ok(())
        });
        if let Some((time, _seen)) = server {
            time.join().unwrap();
        }
        let want = if starts {
            vec![vec!["overbridge".to_owned(), "serve".to_owned()]]
        } else {
            vec![]
        };
        assert_eq!(*started.lock().unwrap(), want);
    }

    // (reply, answer, wants a start)
    #[rstest]
    #[case(None, false, true)]
    #[case(Some("HTTP/1.1 200 OK\r\ncontent-length: 0\r\n\r\n"), true, false)]
    #[case(
        Some("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n"),
        false,
        false
    )]
    fn the_sweep_ping_starts_a_server_only_when_none_answers(
        #[case] reply: Option<&'static str>,
        #[case] owns: bool,
        #[case] starts: bool,
    ) {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let server = reply.map(|result| fake_server(&item.sock(), Some(result)));
        let started = Mutex::new(Vec::<Vec<String>>::new());
        let got = item.owns_sweep_with(Duration::from_millis(500), |cmd| {
            started.lock().unwrap().push(cmd.to_vec());
            Ok(())
        });
        let seen = server.map(|(time, seen)| {
            time.join().unwrap();
            seen.lock().unwrap().clone()
        });
        let want = if starts {
            vec![vec!["overbridge".to_owned(), "serve".to_owned()]]
        } else {
            vec![]
        };
        assert_eq!(got, owns);
        assert_eq!(*started.lock().unwrap(), want);
        assert_eq!(
            seen.map(|text| text.starts_with("GET /sweep HTTP/1.1\r\n")),
            reply.map(|_| true)
        );
    }

    /// Serve one connection: read the request, then run `body` with the stream.
    fn scripted_server(
        sock: &Path,
        body: impl FnOnce(&mut std::os::unix::net::UnixStream) + Send + 'static,
    ) -> JoinHandle<()> {
        fs::create_dir_all(sock.parent().unwrap()).unwrap();
        let listener = UnixListener::bind(sock).unwrap();
        std::thread::spawn(move || {
            let (mut text, _) = listener.accept().unwrap();
            let mut buf = [0_u8; 4096];
            let _n = text.read(&mut buf).unwrap();
            body(&mut text);
        })
    }

    #[test]
    #[expect(
        clippy::disallowed_methods,
        reason = "the real clock is under test: a server that drips a byte inside every read timeout"
    )]
    fn a_server_that_drips_bytes_is_cut_off_by_the_total_deadline() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let time = scripted_server(&item.sock(), |text| {
            // each byte arrives well inside the read timeout, so only the total deadline can end the call
            let _written = text
                .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 1000\r\n\r\n")
                .is_ok();
            for _ in (0..40).take_while(|_| text.write_all(b"x").is_ok()) {
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let entry = CallOptions {
            timeout: Some(Duration::from_millis(100)),
            body: None,
        };
        assert_eq!(item.call("GET", "/status", &entry), None);
        time.join().unwrap();
    }

    #[test]
    fn a_reply_past_the_size_cap_is_none() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let time = scripted_server(&item.sock(), |text| {
            let _written = text.write_all(b"HTTP/1.1 200 OK\r\n\r\n").is_ok();
            let chunk = vec![b'x'; 65536];
            let _sent = (0..100)
                .take_while(|_| text.write_all(&chunk).is_ok())
                .count();
        });
        let entry = CallOptions {
            timeout: Some(Duration::from_secs(5)),
            body: None,
        };
        assert_eq!(item.call("GET", "/big", &entry), None);
        time.join().unwrap();
    }

    #[test]
    fn a_line_break_in_the_path_is_refused_before_anything_is_sent() {
        let tmp = short_tmp();
        let item = client(tmp.path(), false);
        let listener = {
            fs::create_dir_all(item.sock().parent().unwrap()).unwrap();
            UnixListener::bind(item.sock()).unwrap()
        };
        listener.set_nonblocking(true).unwrap();
        assert_eq!(
            item.call("GET", "/x\r\nx-evil: 1", &CallOptions::default()),
            None
        );
        assert!(listener.accept().is_err(), "no connection was made");
    }

    #[test]
    fn config_reads_the_ts_clients_environment() {
        let tmp = short_tmp();
        let root = tmp.path().to_string_lossy().into_owned();
        let env = |key: &str| match key {
            "OVERBRIDGE_ROOT" => Some(root.clone()),
            "OVERBRIDGE_VERSION" => Some("v9.9.9".to_owned()),
            "OVERBRIDGE_BUILD_TIME" => Some("1234.5".to_owned()),
            "OVERBRIDGE_NO_SERVER" => Some("1".to_owned()),
            _ => None,
        };
        let item = Client::from_env(env, 1000, Path::new("/tmp"), vec!["x".to_owned()], at(5));
        assert_eq!(
            item.id,
            BuildId {
                version: "v9.9.9".to_owned(),
                build_time: Some(1234.5)
            }
        );
        assert_eq!(
            (item.disabled, item.started_ms, item.runtime_dir),
            (true, 5_000, PathBuf::from("/tmp"))
        );
        assert_eq!(item.root, fs::canonicalize(tmp.path()).unwrap());
    }
}
