//! The window's thread never blocks on the socket or a child. One thread reads changed keys from `GET /events` and the views
//! they name; another carries out what the user asked. Both send [`Event`]s on a channel the window waits on, so it redraws
//! only when something arrives. Dropping the [`Link`] ends both: the commands thread when its channel closes, the events thread
//! at once, since its socket is shut down.

use std::cell::Cell;
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use ob_feed::link::{Backoff, Cut, Settings as Stream, follow};
use ob_feed::{Feed, Update};
use ob_gui_chat::ChatSection;
use ob_gui_screensaver::ScreensaverSection;
use ob_gui_views::{
    Fetch as _, FetchError, GuiViewsSection, PrKind, Request, ViewKey, std_duration,
};
use ob_proto::identity::WINDOW_HEADER;
use ob_section::Section as _;

use crate::daemon::{Daemon, own_build};
use crate::terminals::ORCHESTRATOR;

/// Three of the daemon's 15 s heartbeats.
const STREAM_IDLE: Duration = Duration::from_secs(45);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Command {
    /// Send it, then read the pane's views again.
    Refresh(Request),
    /// A web link.
    Open(String),
    /// By its `<repo>/<id>` key.
    Press(String),
}

#[derive(Debug)]
pub(crate) enum Event {
    Read(ViewKey, Result<String, FetchError>),
    Stale(ViewKey),
    AppLogs,
    /// A command asked the window to show a workspace.
    Focus,
    ChecksStale {
        queue: bool,
    },
    /// Whether the server is an older build than this window, asked each time the list's stream opens.
    ServerOlder(bool),
    /// For the pane's message row.
    Note(String),
    /// Only the workspace list's threads send this.
    Stream(Signal),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signal {
    Opened,
    Frame,
    Closed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Settings {
    /// None when the launcher did not name one.
    pub(crate) sock: Option<PathBuf>,
}

impl Settings {
    /// `OB_GUI_SOCKET`.
    pub(crate) fn from_lookup(value: impl Fn(&str) -> Option<String>) -> Self {
        Self {
            sock: value("OB_GUI_SOCKET")
                .filter(|text| !text.is_empty())
                .map(PathBuf::from),
        }
    }
}

/// Dropping it stops the threads.
#[derive(Debug)]
pub(crate) struct Link {
    pub(crate) commands: mpsc::Sender<Command>,
    pub(crate) events: async_channel::Receiver<Event>,
    pub(crate) retry: mpsc::Sender<()>,
    _stream: CutOnDrop,
}

#[derive(Debug)]
struct CutOnDrop(Cut);

impl Drop for CutOnDrop {
    fn drop(&mut self) {
        self.0.cut();
    }
}

/// The workspace list when `ws` is none, else its top pane.
fn views(ws: Option<&str>) -> Vec<ViewKey> {
    ws.map_or_else(
        || {
            vec![
                ViewKey::Sidebar,
                ViewKey::Armadas,
                ViewKey::Milestones,
                ViewKey::Components,
                ViewKey::Apps,
                ViewKey::Procs,
                ViewKey::Thread,
                ViewKey::Prs(PrKind::Prs),
                ViewKey::Prs(PrKind::Reviews),
                ViewKey::Requests,
                ViewKey::Proposals,
                ViewKey::Agent(ORCHESTRATOR.to_owned()),
            ]
        },
        |ws| {
            vec![
                ViewKey::Top(ws.to_owned()),
                ViewKey::Turns(ws.to_owned()),
                ViewKey::Apps,
                ViewKey::Milestones,
                ViewKey::Agent(ws.to_owned()),
                ViewKey::DiffPanel(ws.to_owned()),
                ViewKey::WsChecks(ws.to_owned()),
            ]
        },
    )
}

/// What is read before anything changes: the views, plus those the title bar counts.
fn startup(ws: Option<&str>) -> Vec<ViewKey> {
    let mut keys = views(ws);
    // The window's chords work before the @work tab is ever opened.
    keys.push(ViewKey::Bindings);
    match ws {
        // a side of the saved layout may show one
        Some(ws) => keys.extend([
            ViewKey::Tasks(ws.to_owned()),
            ViewKey::Inbox(ws.to_owned()),
            ViewKey::Feedback(ws.to_owned()),
        ]),
        None => keys.extend([ViewKey::Checks, ViewKey::Worklist]),
    }

    keys
}

/// What the threads read, plus the requests for the workspace list.
fn watched(ws: Option<&str>) -> Vec<ViewKey> {
    let mut keys = startup(ws);
    if ws.is_none() {
        keys.push(ViewKey::Review);
    }

    keys
}

/// So the child never stays a zombie, without making the caller wait.
fn reap(mut child: Child) {
    std::thread::spawn(move || child.wait().unwrap_or_default());
}

/// A program that could not be started.
pub(crate) struct SpawnFailed {
    program: &'static str,
    source: std::io::Error,
}

impl std::fmt::Display for SpawnFailed {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}: {}", self.program, self.source)
    }
}

/// Opens `url` in the desktop's browser.
pub(crate) fn open_link(url: &str) -> Result<(), SpawnFailed> {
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

/// Reads queued keys one at a time until the queue closes or `read` returns false. A key queued again while it waits is read
/// once; one queued while it is being read is read once more.
fn read_queued(queued: &mpsc::Receiver<ViewKey>, mut read: impl FnMut(ViewKey) -> bool) {
    let mut waiting = VecDeque::new();
    while let Some(key) = waiting.pop_front().or_else(|| queued.recv().ok()) {
        for next in queued.try_iter() {
            if next != key && !waiting.contains(&next) {
                waiting.push_back(next);
            }
        }
        if !read(key) {
            return;
        }
    }
}

struct Worker {
    ws: Option<String>,
    reads: mpsc::Sender<ViewKey>,
    section: GuiViewsSection,
    daemon: Daemon,
    /// A longer time limit for button presses: the server reads the config before it answers.
    presser: Daemon,
    events: async_channel::Sender<Event>,
    /// Cut once the window drops the [`Link`].
    cut: Cut,
    /// What marks the event stream as a window's, whose close closes the server.
    window_headers: &'static [(&'static str, &'static str)],
}

const OWNING: &[(&str, &str)] = &[(WINDOW_HEADER, "1")];

/// The longest a window's stream stays away: the server counts a longer gap as a closed window.
const WINDOW_RETRY: Duration = Duration::from_secs(1);

impl Worker {
    /// False once the window is gone.
    fn tell(&self, event: Event) -> bool {
        self.events.send_blocking(event).is_ok()
    }

    /// Queues a read, so a slow one never holds up the event thread. False once the window is gone.
    fn read(&self, key: ViewKey) -> bool {
        self.reads.send(key).is_ok()
    }

    fn read_all(&self) -> bool {
        startup(self.ws.as_deref())
            .into_iter()
            .all(|key| self.read(key))
    }

    /// Only the list's thread asks, and a hello that cannot be read keeps the last answer. False once the window is gone.
    fn tell_server_age(&self) -> bool {
        self.ws.is_some()
            || self
                .daemon
                .older_than(&own_build())
                .is_none_or(|older| self.tell(Event::ServerOlder(older)))
    }

    /// For the status bar; false once the window is gone.
    fn signal(&self, signal: Signal) -> bool {
        self.ws.is_some() || self.tell(Event::Stream(signal))
    }

    /// False once the window is gone.
    fn react(&self, update: Update) -> bool {
        self.signal(Signal::Frame) && self.reread(update)
    }

    fn stale(&self, key: ViewKey) -> bool {
        self.ws.is_some() || self.tell(Event::Stale(key))
    }

    /// A workspace's thread reads its header's checks; the list's thread tells the shell.
    fn checks_stale(&self, queue: bool) -> bool {
        self.ws.as_ref().map_or_else(
            || self.tell(Event::ChecksStale { queue }),
            |ws| self.read(ViewKey::WsChecks(ws.clone())),
        )
    }

    fn reread(&self, update: Update) -> bool {
        match update {
            Update::Hello(_) => true,
            Update::Reload => {
                self.stale(ViewKey::AppsUsage)
                    && self.stale(ViewKey::Finished)
                    && self.stale(ViewKey::Repos)
                    && self.stale(ViewKey::Artifacts(None))
                    && self.stale(ViewKey::Automation(String::new()))
                    && self.stale(ViewKey::Releases)
                    && self.stale(ViewKey::Settings)
                    && self.stale(ViewKey::Departures)
                    && self.stale(ViewKey::Chat(String::new()))
                    && self.stale(ViewKey::Feedback(String::new()))
                    && self.read_all()
                    && self.checks_stale(true)
                    && self.checks_stale(false)
            }
            Update::Changed(name) if name == "focus" => {
                self.ws.is_some() || self.tell(Event::Focus)
            }
            Update::Changed(name) if name == "checks:queue" => self.checks_stale(true),
            Update::Changed(name) if name == "checks:history" => self.checks_stale(false),
            Update::Changed(name)
                if matches!(
                    ViewKey::from_changed(&name),
                    Some(
                        ViewKey::AppsUsage
                            | ViewKey::Departures
                            | ViewKey::Stats
                            | ViewKey::Held(_)
                            | ViewKey::Checkout(_)
                            | ViewKey::Finished
                            | ViewKey::Repos
                            | ViewKey::Automation(_)
                            | ViewKey::Releases
                            | ViewKey::Settings
                            | ViewKey::FinishedSummary(_)
                            | ViewKey::FinishedDiff(_)
                            | ViewKey::ArmadaSummary(_)
                            | ViewKey::Artifacts(_)
                            | ViewKey::Chat(_)
                    )
                ) =>
            {
                ViewKey::from_changed(&name).is_none_or(|key| self.stale(key))
            }
            // a workspace's thread reads it; the list's thread watches no workspace, so it tells the shell
            Update::Changed(name)
                if self.ws.is_none()
                    && matches!(ViewKey::from_changed(&name), Some(ViewKey::Feedback(_))) =>
            {
                ViewKey::from_changed(&name).is_none_or(|key| self.stale(key))
            }
            Update::Changed(name) if name == "applogs" => {
                self.ws.is_some() || self.tell(Event::AppLogs)
            }
            Update::Changed(name) => {
                let shown = watched(self.ws.as_deref());
                ViewKey::from_changed(&name)
                    .filter(|key| shown.contains(key))
                    .is_none_or(|key| self.read(key))
            }
        }
    }

    /// The wait between attempts grows while the server is away. One `Feed` lives across reconnects, so the server sends only what
    /// was missed. The wait ends when the window drops `stop`'s sender.
    fn watch(&self, stop: &mpsc::Receiver<()>) {
        let longest = if self.window_headers.is_empty() {
            Duration::MAX
        } else {
            WINDOW_RETRY
        };
        let mut backoff = Backoff::new(
            std_duration(self.section.reconnect_delay).min(longest),
            std_duration(self.section.reconnect_max).min(longest),
        );
        let mut feed = Feed::new();
        loop {
            let Some(connected) = self.attempt(&mut feed) else {
                return;
            };
            if connected {
                backoff.reset();
            }
            match stop.recv_timeout(backoff.wait()) {
                Ok(()) => {
                    stop.try_iter().for_each(drop);
                    backoff.reset();
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// Whether it connected; none once the window is gone. A failure is told to the pane.
    fn attempt(&self, feed: &mut Feed) -> Option<bool> {
        let gone = Cell::new(false);
        let opened = Cell::new(false);
        let link = Stream {
            headers: self.window_headers,
            idle: STREAM_IDLE,
            cut: Some(&self.cut),
        };
        let result = follow(
            self.daemon.sock(),
            feed,
            &link,
            &mut || {
                opened.set(true);
                let read = self.ws.is_some() || self.read(ViewKey::Components);
                if !self.signal(Signal::Opened) || !read || !self.tell_server_age() {
                    gone.set(true);
                }
            },
            &mut |update| {
                if !gone.get() && !self.cut.is_cut() && !self.react(update) {
                    gone.set(true);
                }
            },
        );
        if gone.get() || self.cut.is_cut() || !self.signal(Signal::Closed) {
            return None;
        }
        match result {
            Err(error) if !opened.get() => self
                .tell(Event::Read(
                    ViewKey::Worklist,
                    Err(FetchError::Unavailable(error.to_string())),
                ))
                .then_some(false),
            _ => Some(opened.get()),
        }
    }

    /// The server resolves the config and runs the command; a link it answers is opened here, since only this window can reach the
    /// user's desktop.
    fn press(&self, key: &str) -> String {
        let Some(ws) = self.ws.as_deref() else {
            return format!("{key}: no workspace is open");
        };
        let path = format!("/button/press/{ws}/{key}");
        let reply = match self.presser.call("POST", &path) {
            Ok(reply) => reply,
            Err(error) => return format!("{key}: {error}"),
        };
        let body: serde_json::Value = serde_json::from_str(&reply.body).unwrap_or_default();
        let said = |name: &str| body.get(name).and_then(serde_json::Value::as_str);
        if !(200..300).contains(&reply.status) {
            return format!(
                "{key}: {}",
                said("error").unwrap_or("The server refused it")
            );
        }
        said("open").map_or_else(
            || format!("Ran {key}"),
            |url| {
                open_link(url).map_or_else(|error| error.to_string(), |()| format!("Opened {url}"))
            },
        )
    }

    fn carry_out(&self, command: Command) -> bool {
        match command {
            Command::Refresh(request) => {
                let sent = self.daemon.post(&request.path);
                let told = sent
                    .err()
                    .is_none_or(|error| self.tell(Event::Note(format!("Refresh: {error}"))));

                told && self.read_all()
            }
            Command::Open(url) => {
                let text = open_link(&url)
                    .map_or_else(|error| error.to_string(), |()| format!("Opened {url}"));

                self.tell(Event::Note(text))
            }
            Command::Press(key) => self.tell(Event::Note(self.press(&key))),
        }
    }
}

/// Defaults when it cannot be read.
pub(crate) fn load_section(sock: &Path) -> GuiViewsSection {
    let defaults = GuiViewsSection::default();

    Daemon::new(sock.to_path_buf(), std_duration(defaults.request_timeout))
        .get("/view/config/gui-views")
        .ok()
        .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
        .and_then(|value| GuiViewsSection::load(&serde_json::json!({ "gui-views": value })).ok())
        .unwrap_or(defaults)
}

/// Defaults (chat off) when it cannot be read.
pub(crate) fn load_chat(sock: &Path) -> ChatSection {
    Daemon::new(
        sock.to_path_buf(),
        std_duration(GuiViewsSection::default().request_timeout),
    )
    .get("/view/config/gui-chat")
    .ok()
    .and_then(|body| serde_json::from_str::<serde_json::Value>(&body).ok())
    .and_then(|value| ChatSection::load(&serde_json::json!({ "gui-chat": value })).ok())
    .unwrap_or_default()
}

/// Off when it cannot be read, so a failed read never overrides `enabled: false`.
pub(crate) fn load_screensaver(sock: &Path) -> ScreensaverSection {
    let reply = Daemon::new(
        sock.to_path_buf(),
        std_duration(GuiViewsSection::default().request_timeout),
    )
    .get("/view/config/screensaver");

    screensaver_of(reply.ok().as_deref()).unwrap_or_else(|| {
        log::warn!("the screensaver stays off: its config section could not be read");
        ScreensaverSection {
            enabled: false,
            ..ScreensaverSection::default()
        }
    })
}

fn screensaver_of(body: Option<&str>) -> Option<ScreensaverSection> {
    let value = serde_json::from_str::<serde_json::Value>(body?).ok()?;

    ScreensaverSection::load(&serde_json::json!({ "screensaver": value })).ok()
}

/// None when `settings` names no socket.
pub(crate) fn start(ws: Option<&str>, settings: &Settings) -> Option<Link> {
    let sock = settings.sock.clone()?;
    // closing the window closes the server, but not for a run that quits after its first frame
    let window_headers = if crate::options::is_on(std::env::var("OB_GUI_EXIT").ok()) {
        &[]
    } else {
        OWNING
    };
    let (commands, wanted) = mpsc::channel();
    let (events, arrived) = async_channel::unbounded();
    let ws = ws.map(str::to_owned);
    let (stop, stopped) = mpsc::channel::<()>();
    let retry = stop.clone();
    let cut = Cut::default();
    let stream = CutOnDrop(cut.clone());
    std::thread::spawn(move || {
        let section = load_section(&sock);
        let (reads, queued) = mpsc::channel();
        let reader = Daemon::new(sock.clone(), std_duration(section.request_timeout));
        let told = events.clone();
        std::thread::spawn(move || {
            read_queued(&queued, |key| {
                let body = reader.get(&key.path());

                told.send_blocking(Event::Read(key, body)).is_ok()
            });
        });
        let worker = std::sync::Arc::new(Worker {
            ws,
            reads,
            presser: Daemon::new(
                sock.clone(),
                std_duration(section.config_timeout)
                    .saturating_add(std_duration(section.request_timeout)),
            ),
            daemon: Daemon::new(sock, std_duration(section.request_timeout)),
            section,
            events,
            cut,
            window_headers,
        });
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
        retry,
        _stream: stream,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn only_a_section_that_reads_can_turn_the_screensaver_on() {
        for (body, enabled) in [
            (Some("{}"), Some(true)),
            (Some(r#"{"enabled":false}"#), Some(false)),
            (Some(r#"{"enabled":false,"idle":"soon"}"#), None),
            (Some("no such section"), None),
            (None, None),
        ] {
            let read = screensaver_of(body).map(|section| section.enabled);

            assert_eq!(read, enabled, "{body:?}");
        }
    }

    #[test]
    fn one_rebuild_reads_no_view_and_marks_stats_stale_once() {
        let (events, arrived) = async_channel::unbounded();
        let (reads, queued) = mpsc::channel();
        let sock = PathBuf::from("/nonexistent/s.sock");
        let worker = Worker {
            ws: None,
            section: GuiViewsSection::default(),
            daemon: Daemon::new(sock.clone(), Duration::from_secs(2)),
            presser: Daemon::new(sock, Duration::from_secs(2)),
            events,
            reads,
            cut: Cut::default(),
            window_headers: &[],
        };

        assert!(
            ["perf", "stats", "feedback:ws1"]
                .into_iter()
                .all(|name| worker.reread(Update::Changed(name.to_owned())))
        );

        assert_eq!(queued.try_iter().collect::<Vec<_>>(), []);
        let told: Vec<_> = std::iter::from_fn(|| arrived.try_recv().ok()).collect();
        assert!(
            matches!(
                told.as_slice(),
                [Event::Stale(ViewKey::Stats), Event::Stale(ViewKey::Feedback(ws))] if ws == "ws1"
            ),
            "{told:?}"
        );
    }

    #[test]
    fn keys_queued_behind_a_slow_read_are_read_once_each() {
        let (reads, queued) = mpsc::channel();
        let send = |key| reads.send(key).expect("queued");
        let mut seen = Vec::new();
        send(ViewKey::Sidebar);

        read_queued(&queued, |key| {
            if seen.is_empty() {
                [
                    ViewKey::Sidebar,
                    ViewKey::Apps,
                    ViewKey::Sidebar,
                    ViewKey::Apps,
                ]
                .into_iter()
                .for_each(send);
            }
            seen.push(key);

            seen.len() < 3
        });

        assert_eq!(seen, [ViewKey::Sidebar, ViewKey::Sidebar, ViewKey::Apps]);
    }

    #[test]
    fn the_workspace_list_watches_the_check_queue_for_its_count() {
        assert!(watched(None).contains(&ViewKey::Checks));
    }

    fn settings(pairs: &[(&str, &str)]) -> Settings {
        Settings::from_lookup(|name| {
            pairs
                .iter()
                .find(|(key, _)| *key == name)
                .map(|(_, text)| (*text).to_owned())
        })
    }

    #[test]
    fn requests_and_proposals_are_read_at_startup_so_their_buttons_show() {
        let read = views(None);

        assert_eq!(
            [ViewKey::Requests, ViewKey::Proposals].map(|key| read.contains(&key)),
            [true, true]
        );
    }

    #[test]
    fn the_title_bar_counts_are_read_at_startup() {
        let read = startup(None);

        assert_eq!(
            [ViewKey::Checks, ViewKey::Worklist].map(|key| read.contains(&key)),
            [true, true]
        );
    }

    #[test]
    fn the_environment_names_the_socket() {
        assert_eq!(settings(&[("HOME", "/home/u")]), Settings { sock: None });
        assert_eq!(
            settings(&[("OB_GUI_SOCKET", "/run/s.sock"), ("HOME", "/home/u"),]),
            Settings {
                sock: Some(PathBuf::from("/run/s.sock")),
            }
        );
    }

    #[test]
    fn no_socket_starts_no_threads() {
        assert_eq!(start(Some("w1"), &settings(&[])).map(|_| ()), None);
    }

    /// `/events` announces a list change at once and stays open; the first read of `/view/sidebar` gets `first`, later ones `later`.
    fn answer_list(
        stream: std::os::unix::net::UnixStream,
        reads: &std::sync::atomic::AtomicUsize,
        bodies: (&str, &str),
    ) {
        use std::io::{BufRead as _, BufReader, Write as _};
        use std::sync::atomic::Ordering;

        let mut out = stream.try_clone().expect("clones");
        let mut reader = BufReader::new(stream);
        let mut head = String::new();
        reader.read_line(&mut head).expect("reads the request line");
        let path = head.split(' ').nth(1).unwrap_or_default();
        if path == "/events" {
            out.write_all(b"HTTP/1.0 200 OK\r\ncontent-type: text/event-stream\r\n\r\nevent: snapshot\ndata: {\"seq\":1,\"keys\":{}}\n\n")
                .expect("writes");
            while reads.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
            out.write_all(b"event: changed\nid: 2\ndata: {\"key\":\"sidebar\",\"seq\":2}\n\n")
                .expect("writes");
            let mut rest = String::new();
            while reader.read_line(&mut rest).is_ok_and(|read| read > 0) {}
        } else if path == "/view/config/gui-views"
            || path == "/view/apps"
            || path == "/view/bindings"
            || path == "/view/components"
            || path == "/view/thread"
            || path == "/v1/hello"
            || path == "/view/requests"
            || path == "/view/milestones"
            || path == "/view/proposals"
            || path == "/view/agent/@root"
            || path.starts_with("/view/prs")
        {
            out.write_all(b"HTTP/1.0 200 OK\r\n\r\n{}").expect("writes");
        } else {
            let body = if reads.fetch_add(1, Ordering::SeqCst) == 0 {
                bodies.0
            } else {
                bodies.1
            };
            write!(out, "HTTP/1.0 200 OK\r\n\r\n{body}").expect("writes");
        }
    }

    fn serve_list(sock: &Path, first: &'static str, later: &'static str) {
        let listener = std::os::unix::net::UnixListener::bind(sock).expect("binds");
        std::thread::spawn(move || {
            let reads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            for stream in listener.incoming().flatten() {
                let reads = std::sync::Arc::clone(&reads);
                std::thread::spawn(move || answer_list(stream, &reads, (first, later)));
            }
        });
    }

    #[test]
    fn a_workspace_started_elsewhere_reaches_the_list_when_the_server_announces_it() {
        let dir = PathBuf::from("/tmp").join(format!("obg-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        serve_list(
            &dir.join("s.sock"),
            r#"{"workspaces":["one"]}"#,
            r#"{"workspaces":["one","two"]}"#,
        );
        let link = start(
            None,
            &Settings {
                sock: Some(dir.join("s.sock")),
            },
        )
        .expect("a socket was named");

        let mut reads = Vec::new();
        let mut signals = Vec::new();
        while reads.len() < 2 {
            match link.events.recv_blocking().expect("an event") {
                Event::Read(
                    ViewKey::Apps
                    | ViewKey::Armadas
                    | ViewKey::Milestones
                    | ViewKey::Bindings
                    | ViewKey::Components
                    | ViewKey::Procs
                    | ViewKey::Thread
                    | ViewKey::Prs(_)
                    | ViewKey::Requests
                    | ViewKey::Proposals
                    | ViewKey::Agent(_)
                    | ViewKey::Checks
                    | ViewKey::Worklist,
                    _,
                )
                | Event::Stale(_)
                | Event::ChecksStale { .. }
                | Event::AppLogs => {}
                Event::Read(key, body) => reads.push((key, body)),
                Event::Stream(signal) => signals.push(signal),
                Event::Note(text) => panic!("unexpected note {text}"),
                Event::ServerOlder(older) => assert!(!older, "no hello, so not older"),
                Event::Focus => panic!("nothing asked for a workspace"),
            }
        }

        assert_eq!(signals, [Signal::Opened, Signal::Frame, Signal::Frame]);
        assert_eq!(
            reads,
            [
                (ViewKey::Sidebar, Ok(r#"{"workspaces":["one"]}"#.to_owned())),
                (
                    ViewKey::Sidebar,
                    Ok(r#"{"workspaces":["one","two"]}"#.to_owned())
                ),
            ]
        );
    }

    #[test]
    fn a_server_that_cannot_be_reached_closes_the_stream() {
        let link = start(
            None,
            &Settings {
                sock: Some(PathBuf::from("/nonexistent/s.sock")),
            },
        )
        .expect("a socket was named");

        assert!(matches!(
            link.events.recv_blocking(),
            Ok(Event::Stream(Signal::Closed))
        ));
    }

    #[test]
    fn a_retry_ends_the_wait_before_the_next_attempt() {
        let (events, arrived) = async_channel::unbounded();
        let sock = PathBuf::from("/nonexistent/s.sock");
        let hour = ob_units::Duration::from(ob_units::Millis::from(3_600_000));
        let worker = Worker {
            ws: None,
            section: GuiViewsSection {
                reconnect_delay: hour,
                reconnect_max: hour,
                ..GuiViewsSection::default()
            },
            daemon: Daemon::new(sock.clone(), Duration::from_secs(2)),
            presser: Daemon::new(sock, Duration::from_secs(2)),
            events,
            reads: mpsc::channel().0,
            cut: Cut::default(),
            window_headers: &[],
        };
        let (retry, stop) = mpsc::channel();
        std::thread::spawn(move || worker.watch(&stop));
        let (seen, closed) = mpsc::channel();
        let is_closed = |event| matches!(event, Event::Stream(Signal::Closed));
        std::thread::spawn(move || {
            std::iter::from_fn(|| arrived.recv_blocking().ok())
                .filter_map(|event| is_closed(event).then(|| seen.send(())))
                .for_each(drop);
        });
        let limit = Duration::from_secs(1);
        closed.recv_timeout(limit).expect("the first attempt fails");

        retry.send(()).expect("the watch is waiting");

        closed.recv_timeout(limit).expect("a second attempt fails");
    }
    /// Says `true` when an `/events` stream opens and `false` when the client closes it.
    fn answer_stream(mut stream: std::os::unix::net::UnixStream, seen: &mpsc::Sender<bool>) {
        use std::io::{BufRead as _, BufReader, Read as _, Write as _};

        let mut reader = BufReader::new(stream.try_clone().expect("clones"));
        let mut line = String::new();
        reader.read_line(&mut line).expect("reads the request line");
        stream
            .write_all(b"HTTP/1.0 200 OK\r\n\r\n")
            .expect("writes");
        if line.starts_with("GET /events ") {
            seen.send(true).expect("the test listens");
            reader.read_to_end(&mut Vec::new()).unwrap_or_default();
            seen.send(false).unwrap_or_default();
        }
    }

    fn serve_streams(sock: &Path) -> mpsc::Receiver<bool> {
        let listener = std::os::unix::net::UnixListener::bind(sock).expect("binds");
        let (seen, streams) = mpsc::channel();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = seen.clone();
                std::thread::spawn(move || answer_stream(stream, &seen));
            }
        });

        streams
    }

    #[test]
    fn switching_workspaces_leaves_one_event_stream() {
        let dir = PathBuf::from("/tmp").join(format!("obg-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let streams = serve_streams(&dir.join("s.sock"));
        let settings = Settings {
            sock: Some(dir.join("s.sock")),
        };
        let open = |ws| {
            let link = start(Some(ws), &settings).expect("a socket was named");
            assert_eq!(streams.recv_timeout(Duration::from_secs(5)), Ok(true));
            link
        };

        let mut shown = open("w1");
        for ws in ["w2", "w3"] {
            shown = open(ws);
            assert_eq!(streams.recv_timeout(Duration::from_secs(5)), Ok(false));
        }

        assert_eq!(
            streams.recv_timeout(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout)
        );
        drop(shown);
    }

    /// Returns the request lines it saw.
    fn answer_each(
        replies: Vec<&'static str>,
        sock: &Path,
    ) -> std::thread::JoinHandle<Vec<String>> {
        use std::io::{BufRead as _, BufReader, Write as _};

        let listener = std::os::unix::net::UnixListener::bind(sock).expect("binds");
        std::thread::spawn(move || {
            let mut seen = Vec::new();
            for reply in replies {
                let (mut stream, _) = listener.accept().expect("accepts");
                let mut line = String::new();
                BufReader::new(stream.try_clone().expect("clones"))
                    .read_line(&mut line)
                    .expect("reads");
                seen.push(line.trim().to_owned());
                stream.write_all(reply.as_bytes()).expect("writes");
            }
            seen
        })
    }

    #[test]
    fn a_press_is_one_post_to_the_server_and_its_answer_is_the_note() {
        let dir = PathBuf::from("/tmp").join(format!("obg-press-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let sock = dir.join("s.sock");
        let server = answer_each(
            vec![
                "HTTP/1.0 200 OK\r\n\r\n{\"ok\":true,\"ran\":\"app/check\"}",
                "HTTP/1.0 404 Not Found\r\n\r\n{\"error\":\"no such button in the config\"}",
                "HTTP/1.0 200 OK\r\n\r\nnot json",
            ],
            &sock,
        );
        let (events, _arrived) = async_channel::unbounded();
        let worker = Worker {
            ws: Some("w1".to_owned()),
            section: GuiViewsSection::default(),
            daemon: Daemon::new(sock.clone(), Duration::from_secs(2)),
            presser: Daemon::new(sock, Duration::from_secs(2)),
            events,
            reads: mpsc::channel().0,
            cut: Cut::default(),
            window_headers: &[],
        };

        let notes = [
            worker.press("app/check"),
            worker.press("app/nope"),
            worker.press("app/odd"),
        ];

        assert_eq!(
            notes,
            [
                "Ran app/check".to_owned(),
                "app/nope: no such button in the config".to_owned(),
                "Ran app/odd".to_owned(),
            ]
        );
        assert_eq!(
            server.join().expect("server"),
            [
                "POST /button/press/w1/app/check HTTP/1.1",
                "POST /button/press/w1/app/nope HTTP/1.1",
                "POST /button/press/w1/app/odd HTTP/1.1",
            ]
        );
    }
}
