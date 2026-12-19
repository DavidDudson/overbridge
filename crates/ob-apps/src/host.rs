//! The machine an app runs on, as four small traits ([`Procs`], [`Probe`], [`Shell`], [`Pace`]) and the real one, [`System`].

use std::io::{Read as _, Write as _};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs as _};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

/// How an app is asked whether it is up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ready {
    /// Any answer to a GET on `url` (its `{port}` filled in).
    Http(String),
    /// A connection to `port`, else the app's own port.
    Tcp(Option<u16>),
}

/// What an app asks of the processes: who lives, and the signals that end a group.
pub trait Procs {
    /// The process exists and is not a zombie.
    fn alive(&self, pid: u32) -> bool;
    /// Some process of the group is still there.
    fn group_alive(&self, pgid: u32) -> bool;
    /// `SIGTERM`, or `SIGKILL` when `kill`, to the whole group.
    fn signal_group(&self, pgid: u32, kill: bool);
}

/// What an app asks of the network.
pub trait Probe {
    /// Nothing listens on the port now.
    fn port_free(&self, port: u16) -> bool;
    /// The app answers its ready check.
    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool;
}

/// What an app asks of the shell: commands run to their end and an app started detached.
pub trait Shell {
    /// `sh -c cmd` in `cwd`, run to its end: the exit code and, with no `log`, what it printed (stderr, else stdout); none when it could not start.
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)>;
    /// `sh -c cmd` in a process group of its own, output to `log`: its pid.
    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32>;
}

/// What an app asks of the clock and the desktop.
pub trait Pace {
    fn sleep_ms(&self, ms: u64);
    fn now_ms(&self) -> u64;
    fn open_browser(&self, url: &str);
}

/// Everything an app asks of the machine.
pub trait Host: Procs + Probe + Shell + Pace {}

impl<T: Procs + Probe + Shell + Pace> Host for T {}

/// The real machine.
#[derive(Debug, Clone, Copy, Default)]
pub struct System;

fn pid_of(count: u32) -> Option<rustix::process::Pid> {
    rustix::process::Pid::from_raw(i32::try_from(count).ok()?)
}

fn proc_state(pid: u32) -> Option<char> {
    if let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        let close = stat.rfind(')')?;

        return stat.get(close.saturating_add(2)..)?.chars().next();
    }

    if Path::new("/proc/self").exists() {
        return None;
    }
    let out = Command::new("ps")
        .args(["-o", "stat=", "-p", &pid.to_string()])
        .stderr(Stdio::null())
        .output()
        .ok()?;

    String::from_utf8_lossy(&out.stdout).trim().chars().next()
}

impl Procs for System {
    fn alive(&self, pid: u32) -> bool {
        proc_state(pid).is_some_and(|item| item != 'Z')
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

/// `http://host[:port][/path]` answered at all within a second: any status counts.
fn http_answers(url: &str) -> bool {
    if url.starts_with("https://") {
        return https_answers(url);
    }
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let (authority, path) = rest
        .split_once('/')
        .map_or((rest, ""), |(first, part)| (first, part));
    let target = if authority.contains(':') {
        authority.to_owned()
    } else {
        format!("{authority}:80")
    };
    let Some(addr) = target
        .to_socket_addrs()
        .ok()
        .and_then(|mut first| first.next())
    else {
        return false;
    };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_secs(1)) else {
        return false;
    };
    let second = Some(Duration::from_secs(1));

    stream.set_read_timeout(second).unwrap_or_default();
    stream.set_write_timeout(second).unwrap_or_default();
    let request = format!("GET /{path} HTTP/1.1\r\nHost: {authority}\r\nConnection: close\r\n\r\n");

    stream.write_all(request.as_bytes()).is_ok() && {
        let mut first = [0_u8; 1];

        stream.read(&mut first).is_ok_and(|count| count > 0)
    }
}

/// `https://…` answered at all within a second: any status counts, a redirect is not followed (what `curl` does by default).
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

/// Replace `{port}` in a command or url.
#[must_use]
pub fn with_port(text: &str, port: Option<u16>) -> String {
    // built in two pieces: a literal `{port}` reads as a format string to clippy

    text.replace(
        ["{", "port}"].concat().as_str(),
        &port.map_or_default(|part| part.to_string()),
    )
}
