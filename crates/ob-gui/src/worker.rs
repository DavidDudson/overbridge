//! The threads behind the top pane: the change stream, the reads it asks for, and the commands the pane's keys give.
//!
//! The window's thread never blocks on the socket or a child. One thread reads the changed keys from `GET /events` and reads the
//! views they name; another carries out what the user asked (refresh, open a link, press a button). Both send what happened to the window
//! as [`Event`]s on a channel the window waits on, so it redraws when a read arrived and at no other time. Dropping the [`Link`] ends both:
//! the commands thread when its channel closes, the events thread at its next wait or frame.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_gui_views::{
    Fetch as _, FetchError, Frames, GuiViewsSection, Press, Request, ViewKey, press_plan,
    std_duration,
};
use ob_section::Section as _;

use crate::daemon::Daemon;

/// What the user asked, for the commands thread.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    /// Send this request, then read the pane's views again.
    Refresh(Request),
    /// Open a web link.
    Open(String),
    /// Press the button with this `<repo>/<id>` key.
    Press(String),
}

/// What happened, for the window.
#[derive(Debug)]
pub(crate) enum Event {
    /// A view was read, or could not be.
    Read(ViewKey, Result<String, FetchError>),
    /// A line for the pane's message row.
    Note(String),
}

/// Where the server is and who the pane is for, from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// The server's socket; none when the launcher did not name one.
    pub(crate) sock: Option<PathBuf>,
    /// The folder holding the workspaces.
    pub(crate) root: PathBuf,
    /// The `overbridge` command that prints the config.
    pub(crate) bin: String,
}

impl Settings {
    /// Reads `OB_GUI_SOCKET`, `OB_GUI_ROOT` (else `$HOME/workspaces`) and `OB_GUI_OVERBRIDGE` (else `overbridge`) through `value`.
    pub(crate) fn from_lookup(value: impl Fn(&str) -> Option<String>) -> Self {
        let set = |name: &str| value(name).filter(|text| !text.is_empty());

        Self {
            sock: set("OB_GUI_SOCKET").map(PathBuf::from),
            root: set("OB_GUI_ROOT").map_or_else(
                || PathBuf::from(set("HOME").unwrap_or_default()).join("workspaces"),
                PathBuf::from,
            ),
            bin: set("OB_GUI_OVERBRIDGE").unwrap_or_else(|| "overbridge".to_owned()),
        }
    }
}

/// The window's end of the threads. Dropping it stops them.
#[derive(Debug)]
pub(crate) struct Link {
    pub(crate) commands: mpsc::Sender<Command>,
    pub(crate) events: async_channel::Receiver<Event>,
}

/// The views the threads read: the workspace list when there is no workspace, else the top pane of `ws`.
fn views(ws: Option<&str>) -> Vec<ViewKey> {
    ws.map_or_else(
        || vec![ViewKey::Sidebar],
        |ws| vec![ViewKey::Top(ws.to_owned()), ViewKey::Worklist],
    )
}

/// Runs `process` and returns what it printed, or none when it failed or ran past `limit` (it is then killed).
fn run_bounded(mut process: Process, limit: Duration) -> Option<String> {
    let mut child = process
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut out = child.stdout.take()?;
    let (done, printed) = mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let read = out.read_to_string(&mut text);
        done.send(read.ok().map(|_| text)).unwrap_or_default();
    });
    let text = printed.recv_timeout(limit).ok().flatten();
    if text.is_none() {
        child.kill().unwrap_or_default();
    }
    child.wait().unwrap_or_default();

    text
}

/// `overbridge config show [dir]` as JSON.
fn config_of(
    settings: &Settings,
    dir: Option<&Path>,
    limit: Duration,
) -> Option<serde_json::Value> {
    let mut process = Process::new(&settings.bin);
    process.args(["config", "show"]).args(dir);

    serde_json::from_str(&run_bounded(process, limit)?).ok()
}

/// Waits on a child so it never stays a zombie, without making the caller wait.
fn reap(mut child: Child) {
    std::thread::spawn(move || child.wait().unwrap_or_default());
}

/// A program that could not be started.
struct SpawnFailed {
    program: &'static str,
    source: std::io::Error,
}

impl std::fmt::Display for SpawnFailed {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.program, self.source)
    }
}

/// Opens `url` in the desktop's browser.
fn open_link(url: &str) -> Result<(), SpawnFailed> {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let child = Process::new(opener)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| SpawnFailed {
            program: opener,
            source,
        })?;
    reap(child);

    Ok(())
}

/// Starts a button's command detached, in the repo's worktree.
fn run_command(dir: &Path, command: &str, env: &[(String, String)]) -> Result<(), SpawnFailed> {
    use std::os::unix::process::CommandExt as _;

    let child = Process::new("sh")
        .args(["-c", command])
        .envs(env.iter().map(|(name, text)| (name, text)))
        .current_dir(dir)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|source| SpawnFailed {
            program: "sh",
            source,
        })?;
    reap(child);

    Ok(())
}

struct Worker {
    ws: Option<String>,
    settings: Settings,
    section: GuiViewsSection,
    daemon: Daemon,
    events: async_channel::Sender<Event>,
}

impl Worker {
    /// Sends `event`; false once the window is gone.
    fn tell(&self, event: Event) -> bool {
        self.events.send_blocking(event).is_ok()
    }

    /// Reads `key` and sends the result; false once the window is gone.
    fn read(&self, key: ViewKey) -> bool {
        let body = self.daemon.get(&key.path());

        self.tell(Event::Read(key, body))
    }

    fn read_all(&self) -> bool {
        views(self.ws.as_deref()).into_iter().all(|key| self.read(key))
    }

    /// Follows one open change stream until it closes; false once the window is gone.
    fn follow(&self, mut reader: impl std::io::BufRead) -> bool {
        let mut frames = Frames::new();
        loop {
            let Ok(chunk) = reader.fill_buf() else {
                return true;
            };
            if chunk.is_empty() {
                return true;
            }
            let keys = frames.push(chunk);
            let used = chunk.len();
            reader.consume(used);
            let shown = views(self.ws.as_deref());
            if !keys
                .into_iter()
                .filter(|key| shown.contains(key))
                .all(|key| self.read(key))
            {
                return false;
            }
        }
    }

    /// Keeps a change stream open, with the wait between attempts growing while the server is away. The wait ends when the window drops
    /// `stop`'s sender.
    fn watch(&self, stop: &mpsc::Receiver<()>) {
        let first = std_duration(self.section.reconnect_delay);
        let longest = std_duration(self.section.reconnect_max);
        let mut delay = first;
        loop {
            let Some(connected) = self.attempt() else {
                return;
            };
            if connected {
                delay = first;
            }
            if matches!(
                stop.recv_timeout(delay),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ) {
                return;
            }
            delay = delay.saturating_mul(2).min(longest);
        }
    }

    /// One try at the change stream: whether it connected, or none once the window is gone. A failure is told to the pane.
    fn attempt(&self) -> Option<bool> {
        match self.daemon.open_events() {
            Ok(reader) => (self.read_all() && self.follow(reader)).then_some(true),
            Err(error) => self
                .tell(Event::Read(ViewKey::Worklist, Err(error)))
                .then_some(false),
        }
    }

    fn press(&self, key: &str) -> String {
        let Some(ws) = self.ws.as_deref() else {
            return format!("{key}: no workspace is open");
        };
        let Some((repo, _id)) = key.split_once('/') else {
            return format!("{key} is not a button key");
        };
        let dir = self.settings.root.join(ws).join(repo);
        let limit = std_duration(self.section.config_timeout);
        let Some(config) = config_of(&self.settings, Some(&dir), limit) else {
            return "could not read the config for the button".to_owned();
        };
        match press_plan(&config, key, ws) {
            Ok(Press::Run { repo, command, env }) => run_command(
                &self.settings.root.join(ws).join(repo),
                &command,
                &env,
            )
            .map_or_else(|error| error.to_string(), |()| format!("ran {key}")),
            Ok(Press::Open(url)) => {
                open_link(&url).map_or_else(|error| error.to_string(), |()| format!("opened {url}"))
            }
            Err(refusal) => format!("{key}: {refusal}"),
        }
    }

    fn carry_out(&self, command: Command) -> bool {
        match command {
            Command::Refresh(request) => {
                let sent = self.daemon.post(&request.path);
                let told = sent
                    .err()
                    .is_none_or(|error| self.tell(Event::Note(format!("refresh: {error}"))));

                told && self.read_all()
            }
            Command::Open(url) => {
                let text = open_link(&url)
                    .map_or_else(|error| error.to_string(), |()| format!("opened {url}"));

                self.tell(Event::Note(text))
            }
            Command::Press(key) => self.tell(Event::Note(self.press(&key))),
        }
    }
}

/// Starts the threads for the pane of `ws`, or for the workspace list when `ws` is none; none when `settings` names no socket.
pub(crate) fn start(ws: Option<&str>, settings: Settings) -> Option<Link> {
    let sock = settings.sock.clone()?;
    let (commands, wanted) = mpsc::channel();
    let (events, arrived) = async_channel::unbounded();
    let ws = ws.map(str::to_owned);
    std::thread::spawn(move || {
        let defaults = GuiViewsSection::default();
        let section = config_of(&settings, None, std_duration(defaults.config_timeout))
            .and_then(|config| GuiViewsSection::load(&config).ok())
            .unwrap_or(defaults);
        let worker = std::sync::Arc::new(Worker {
            ws,
            daemon: Daemon::new(sock, std_duration(section.request_timeout)),
            settings,
            section,
            events,
        });
        let (stop, stopped) = mpsc::channel::<()>();
        let watching = std::sync::Arc::clone(&worker);
        std::thread::spawn(move || watching.watch(&stopped));
        while let Ok(command) = wanted.recv() {
            if !worker.carry_out(command) {
                break;
            }
        }
        drop(stop);
    });

    Some(Link {
        commands,
        events: arrived,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn settings(pairs: &[(&str, &str)]) -> Settings {
        Settings::from_lookup(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, text)| (*text).to_owned())
        })
    }

    #[test]
    fn the_environment_names_the_socket_root_and_command_with_defaults() {
        assert_eq!(
            settings(&[("HOME", "/home/u")]),
            Settings {
                sock: None,
                root: PathBuf::from("/home/u/workspaces"),
                bin: "overbridge".to_owned()
            }
        );
        assert_eq!(
            settings(&[
                ("OB_GUI_SOCKET", "/run/s.sock"),
                ("OB_GUI_ROOT", "/w"),
                ("OB_GUI_OVERBRIDGE", "/bin/ob"),
                ("HOME", "/home/u"),
            ]),
            Settings {
                sock: Some(PathBuf::from("/run/s.sock")),
                root: PathBuf::from("/w"),
                bin: "/bin/ob".to_owned()
            }
        );
    }

    #[test]
    fn no_socket_starts_no_threads() {
        assert_eq!(start(Some("w1"), settings(&[])).map(|_| ()), None);
    }

    /// A fake server on `sock`: `/events` announces a change of the workspace list at once and then stays open; the first read of
    /// `/view/sidebar` gets `first` and every later one `later`.
    fn serve_list(sock: &Path, first: &'static str, later: &'static str) {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let listener = std::os::unix::net::UnixListener::bind(sock).expect("binds");
        std::thread::spawn(move || {
            let reads = std::sync::Arc::new(AtomicUsize::new(0));
            for stream in listener.incoming().flatten() {
                let reads = std::sync::Arc::clone(&reads);
                std::thread::spawn(move || {
                    let mut stream = stream;
                    let mut head = String::new();
                    let mut reader = BufReader::new(stream.try_clone().expect("clones"));
                    reader.read_line(&mut head).expect("reads the request line");
                    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
                    if path == "/events" {
                        stream
                            .write_all(b"HTTP/1.0 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: changed\ndata: {\"key\":\"sidebar\"}\n\n")
                            .expect("writes");
                        let mut rest = String::new();
                        while reader.read_line(&mut rest).is_ok_and(|read| read > 0) {}
                    } else {
                        let body = if reads.fetch_add(1, Ordering::SeqCst) == 0 { first } else { later };
                        write!(stream, "HTTP/1.0 200 OK\r\n\r\n{body}").expect("writes");
                    }
                });
            }
        });
    }

    #[test]
    fn a_workspace_started_elsewhere_reaches_the_list_when_the_server_announces_it() {
        let dir = PathBuf::from("/tmp").join(format!("obg-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        serve_list(&dir.join("s.sock"), r#"{"workspaces":["one"]}"#, r#"{"workspaces":["one","two"]}"#);
        let link = start(
            None,
            Settings {
                sock: Some(dir.join("s.sock")),
                root: dir.clone(),
                bin: "/nonexistent/overbridge".to_owned(),
            },
        )
        .expect("a socket was named");

        let reads: Vec<_> = (0..2)
            .map(|_| match link.events.recv_blocking().expect("a read") {
                Event::Read(key, body) => (key, body),
                Event::Note(text) => panic!("unexpected note {text}"),
            })
            .collect();

        assert_eq!(
            reads,
            [
                (ViewKey::Sidebar, Ok(r#"{"workspaces":["one"]}"#.to_owned())),
                (ViewKey::Sidebar, Ok(r#"{"workspaces":["one","two"]}"#.to_owned())),
            ]
        );
    }

    #[test]
    fn a_command_that_prints_is_read_and_one_that_overruns_is_killed() {
        let mut quick = Process::new("echo");
        quick.arg("hi");
        assert_eq!(
            run_bounded(quick, Duration::from_secs(5)),
            Some("hi\n".to_owned())
        );
        let mut slow = Process::new("sleep");
        slow.arg("30");
        assert_eq!(run_bounded(slow, Duration::from_millis(100)), None);
    }
}
