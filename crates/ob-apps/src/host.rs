//! The machine an app runs on: [`Procs`], [`Probe`], [`Shell`], [`Pace`] and the real [`System`].

use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use url::{Position, Url};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
    /// Any answer to a GET, with `{port}` filled in.
    Http(String),
    /// The app's own port when `None`.
    Tcp(Option<u16>),
}

pub trait Procs {
    /// A zombie does not count.
    fn alive(&self, pid: u32) -> bool;
    fn cwd(&self, pid: u32) -> Option<PathBuf>;
    fn group_alive(&self, pgid: u32) -> bool;
    /// `SIGKILL` when `kill`, else `SIGTERM`.
    fn signal_group(&self, pgid: u32, kill: bool);
}

pub trait Probe {
    fn port_free(&self, port: u16) -> bool;
    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool;
}

pub trait Shell {
    /// Through `sh -c`: the exit code and, with no `log`, what it printed (stderr, else stdout); none when it could not start.
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)>;
    /// Through `sh -c`, in a process group of its own, output to `log`.
    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32>;
}

pub trait Pace {
    fn sleep_ms(&self, ms: u64);
    fn now_ms(&self) -> u64;
    fn open_browser(&self, url: &str);
}

pub trait Host: Procs + Probe + Shell + Pace {}

impl<T: Procs + Probe + Shell + Pace> Host for T {}

#[derive(Debug, Clone, Copy, Default)]
pub struct System;

fn pid_of(count: u32) -> Option<rustix::process::Pid> {
    rustix::process::Pid::from_raw(i32::try_from(count).ok()?)
}

impl Procs for System {
    fn cwd(&self, pid: u32) -> Option<PathBuf> {
        if Path::new("/proc/self").exists() {
            return std::fs::read_link(format!("/proc/{pid}/cwd")).ok();
        }
        let out = Command::new("lsof")
            .args(["-a", "-d", "cwd", "-Fn", "-p", &pid.to_string()])
            .stderr(Stdio::null())
            .output()
            .ok()?;

        String::from_utf8_lossy(&out.stdout)
            .lines()
            .find_map(|line| line.strip_prefix('n'))
            .map(PathBuf::from)
    }

    fn alive(&self, pid: u32) -> bool {
        ob_fs::liveness::pid_alive(pid)
    }

    fn group_alive(&self, pgid: u32) -> bool {
        pid_of(pgid).is_some_and(|part| rustix::process::test_kill_process_group(part).is_ok())
    }

    fn signal_group(&self, pgid: u32, kill: bool) {
        let signal = if kill {
            rustix::process::Signal::KILL
        } else {
            rustix::process::Signal::TERM
        };

        if let Some(part) = pid_of(pgid) {
            // a group that is already gone is the goal
            rustix::process::kill_process_group(part, signal).unwrap_or_default();
        }
    }
}

impl Probe for System {
    fn port_free(&self, port: u16) -> bool {
        TcpListener::bind(("127.0.0.1", port)).is_ok()
            && TcpListener::bind((Ipv6Addr::LOCALHOST, port))
                .map_or_else(|error| error.kind() != ErrorKind::AddrInUse, |_| true)
    }

    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool {
        match ready {
            Ready::Http(url) => http_answers(&with_port(url, port)),
            Ready::Tcp(own) => own.or(port).is_some_and(|part| {
                TcpStream::connect_timeout(
                    &SocketAddr::from(([127, 0, 0, 1], part)),
                    Duration::from_secs(1),
                )
                .is_ok()
            }),
        }
    }
}

impl Shell for System {
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)> {
        let mut ch = Command::new("sh");

        ch.args(["-c", cmd]).current_dir(cwd).stdin(Stdio::null());

        let Some(path) = log else {
            let out = ch.output().ok()?;
            let text = |byte: &[u8]| String::from_utf8_lossy(byte).trim().to_owned();
            let (stderr, stdout) = (text(&out.stderr), text(&out.stdout));

            return Some((
                out.status.code().unwrap_or(-1),
                if stderr.is_empty() { stdout } else { stderr },
            ));
        };
        let file = open_log_append(path)?;

        ch.stdout(file.try_clone().ok()?).stderr(file);

        ch.status()
            .ok()
            .map(|item| (item.code().unwrap_or(-1), String::new()))
    }

    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32> {
        use std::os::unix::process::CommandExt as _;

        let file = open_log_append(log)?;
        let child = Command::new("sh")
            .args(["-c", cmd])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(file.try_clone().ok()?)
            .stderr(file)
            .process_group(0)
            .spawn()
            .ok()?;

        // detached: the app outlives this process, and a zombie is the init's to reap
        Some(child.id())
    }
}

impl Pace for System {
    fn sleep_ms(&self, ms: u64) {
        // the real clock of a command that waits on an app it started: the callers bound every wait
        ob_fs::Pace::pause(&ob_fs::SystemPace, Duration::from_millis(ms));
    }

    fn now_ms(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |span| {
                u64::try_from(span.as_millis()).unwrap_or(u64::MAX)
            })
    }

    fn open_browser(&self, url: &str) {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };

        // best effort: no opener installed is fine
        Command::new(opener)
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_or_default(drop);
    }
}

fn open_log_append(log: &Path) -> Option<std::fs::File> {
    std::fs::OpenOptions::new().append(true).open(log).ok()
}

/// `url` as a plain HTTP page. An empty port (no port known to fill in) is no page, where [`Url`] would read 80.
fn http_page(url: &str) -> Option<Url> {
    let authority = url.strip_prefix("http://")?.split(['/', '?', '#']).next()?;

    (!authority.ends_with(':'))
        .then(|| Url::parse(url).ok())
        .flatten()
}

/// Any status within a second counts.
fn http_answers(url: &str) -> bool {
    if url.starts_with("https://") {
        return https_answers(url);
    }
    let Some(page) = http_page(url) else {
        return false;
    };
    let authority = &page[Position::BeforeHost..Position::AfterPort];
    let path = &page[Position::BeforePath..Position::AfterQuery];
    let request = format!("GET {path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");

    page.socket_addrs(|| None)
        .is_ok_and(|found| any_answers(&found, &request))
}

/// A name can resolve to both loopbacks while the app listens on one.
fn any_answers(addrs: &[SocketAddr], request: &str) -> bool {
    addrs.iter().any(|addr| answers_at(*addr, request))
}

fn answers_at(addr: SocketAddr, request: &str) -> bool {
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(1)) else {
        return false;
    };
    let second = Some(Duration::from_secs(1));

    stream.set_read_timeout(second).unwrap_or_default();
    stream.set_write_timeout(second).unwrap_or_default();

    stream.write_all(request.as_bytes()).is_ok() && {
        let mut first = [0_u8; 1];

        stream.read(&mut first).is_ok_and(|count| count > 0)
    }
}

/// Any status within a second counts; a redirect is not followed (what `curl` does by default).
fn https_answers(url: &str) -> bool {
    Command::new("curl")
        .args([
            "--silent",
            "--output",
            "/dev/null",
            "--max-time",
            "1",
            "--",
            url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

#[must_use]
pub fn with_port(text: &str, port: Option<u16>) -> String {
    // built in two pieces: a literal `{port}` reads as a format string to clippy

    text.replace(
        ["{", "port}"].concat().as_str(),
        &port.map_or_default(|part| part.to_string()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ready_url_with_no_port_to_fill_in_names_no_page() {
        let cases = [
            ("http://localhost:3000/up", Some(Some(3000))),
            ("http://localhost/up", Some(Some(80))),
            ("http://localhost:/up", None),
            ("http://localhost:", None),
            ("ftp://localhost/up", None),
            ("http://[::1]/", Some(Some(80))),
        ];

        for (url, port) in cases {
            let found = http_page(url).map(|page| page.port_or_known_default());

            assert_eq!(found, port, "{url}");
        }
    }

    #[test]
    fn a_bracketed_host_with_no_port_is_reached_on_80() {
        let found = http_page("http://[::1]/").and_then(|page| page.socket_addrs(|| None).ok());

        assert_eq!(
            found,
            Some(vec![SocketAddr::from((Ipv6Addr::LOCALHOST, 80))])
        );
    }

    #[test]
    fn a_later_address_answers_when_the_first_refuses() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();

            stream.read(&mut [0_u8; 64]).unwrap_or_default();
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
        });
        let addrs = [
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
            SocketAddr::from(([127, 0, 0, 1], port)),
        ];

        assert!(any_answers(&addrs, "GET / HTTP/1.1\r\n\r\n"));
        server.join().unwrap();
    }
}
