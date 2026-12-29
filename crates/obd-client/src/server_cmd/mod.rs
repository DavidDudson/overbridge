//! `overbridge server status|stop|restart` and `overbridge serve`: look at, stop and start the
//! daemon. Decisions run over a [`Host`] so tests answer from a table; [`real`] does the I/O.

use std::io::Write;

use ob_daemon_proto::handshake::BuildId;
use serde_json::Value;

use crate::Handshake;

mod real;

pub use real::{ensure_server, serve, server, sidebar_duties};

/// The commands served here, as the leading words `ob` routes on.
pub const ROUTES: &[&[&str]] = &[&["server"], &["serve"]];

const USAGE: &str = "usage: overbridge server status [--json] | stop [--force] | restart";
/// How long `stop` waits for the daemon to finish what runs.
const STOP_GRACE_MS: u64 = 15_000;
/// How long a killed daemon is waited for.
const KILL_GRACE_MS: u64 = 5_000;
/// How long `restart` waits for the new daemon to answer.
const START_WAIT_MS: u64 = 10_000;
const TERM_STEP_MS: u64 = 100;
/// A new daemon answers within tens of milliseconds, and the window waits on it.
const START_STEP_MS: u64 = 10;
const KILL_STEP_MS: u64 = 50;
/// A pid file outlives a crash and the OS may hand its pid to anything: only a process named like ours counts.
const SERVER_NAMES: [&str; 4] = ["bun", "overbridge", "node", "obd"];

/// What looks at the daemon.
pub(crate) trait Probe {
    /// The daemon's `GET /status` body, when one answers.
    fn status(&self) -> Option<Value>;
    /// The pid the pid file holds.
    fn pid_file(&self) -> Option<u32>;
    fn alive(&self, pid: u32) -> bool;
    /// The process's command name.
    fn comm(&self, pid: u32) -> Option<String>;
    /// Whether the process is provably this root's daemon, which is what stopping it unasked takes.
    fn serves(&self, pid: u32) -> bool;
    /// The version of this process, the client that asks.
    fn client_version(&self) -> String;
}

/// What acts on the daemon.
pub(crate) trait Control {
    fn terminate(&self, pid: u32);
    fn kill(&self, pid: u32);
    /// Start a daemon detached, past the start throttle; false when none can be started.
    fn spawn(&self) -> bool;
}

/// The clock, so a wait is a loop over a time that tests move by hand.
pub(crate) trait Clock {
    fn now_ms(&self) -> u64;
    fn sleep_ms(&self, ms: u64);
}

/// The files a stop leaves and removes.
pub(crate) trait Marks {
    /// Why the last start failed, when one did.
    fn start_error(&self) -> Option<String>;
    /// Mark that the daemon is being stopped, so the watchdog does not bring it back.
    fn mark_stopping(&self, pid: u32);
    fn clear_stopping(&self);
    /// Remove the pid file and the socket a crash left behind.
    fn clear_files(&self);
}

/// Everything the commands need from the machine.
pub(crate) trait Host: Probe + Control + Clock + Marks {}

impl<Machine: Probe + Control + Clock + Marks> Host for Machine {}

/// Why a command did not run: the words after `overbridge: `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// An unknown or missing `server` action.
    ServerUsage,
    /// A word after `serve`.
    ServeUsage,
    /// No obd to run.
    NoObd,
    /// obd could not start.
    Spawn(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ServerUsage => out.write_str(USAGE),
            Self::ServeUsage => out.write_str("usage: overbridge serve"),
            Self::NoObd => {
                out.write_str("obd is not installed: set OVERBRIDGE_OBD_BIN or put obd on the PATH")
            }
            Self::Spawn(why) => out.write_str(why),
        }
    }
}

impl std::error::Error for Refusal {}

fn say(out: &mut dyn Write, text: &str) {
    let _written = writeln!(out, "{text}").is_ok();
}

fn count(value: Option<&Value>) -> String {
    match value {
        Some(Value::Number(number)) => number.to_string(),
        _ => "0".to_owned(),
    }
}

fn text_or(value: Option<&Value>, fallback: &str) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => fallback.to_owned(),
    }
}

fn whole(value: Option<&Value>) -> u64 {
    value.and_then(Value::as_u64).unwrap_or(0)
}

fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null | Value::Bool(false)) => false,
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Number(number)) => number.as_f64().is_some_and(|float| float != 0.0),
        Some(_) => true,
    }
}

fn duration(ms: u64) -> String {
    let secs = ms / 1000;
    if secs < 60 {
        return format!("{secs}s");
    }
    let mins = secs / 60;
    if mins < 60 {
        return format!("{mins}m {}s", secs % 60);
    }
    let hours = mins / 60;
    if hours < 24 {
        format!("{hours}h {}m", mins % 60)
    } else {
        format!("{}d {}h", hours / 24, hours % 24)
    }
}

fn ago(at: Option<&Value>, now_ms: u64) -> String {
    if truthy(at) {
        format!("{} ago", duration(now_ms.saturating_sub(whole(at))))
    } else {
        "never".to_owned()
    }
}

/// Every cache's per-key counters, later caches replacing an earlier one's key, sorted by key.
fn key_rows(status: &Value) -> Vec<(String, &Value)> {
    let places = [
        status.get("keys"),
        status.pointer("/perf/keys"),
        status.pointer("/prBatch/cache/keys"),
        status.pointer("/worklist/run/keys"),
        status.pointer("/worklist/boards/keys"),
    ];
    let mut rows: Vec<(String, &Value)> = Vec::new();

    for (key, counters) in places
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
        .flatten()
    {
        match rows.iter_mut().find(|(known, _)| known == key) {
            Some(row) => row.1 = counters,
            None => rows.push((key.clone(), counters)),
        }
    }
    rows.sort_by(|(left, _), (right, _)| left.cmp(right));
    rows
}

fn key_lines(status: &Value, now_ms: u64) -> Vec<String> {
    let rows = key_rows(status);
    let width = rows.iter().map(|(key, _)| key.chars().count()).max();
    let Some(width) = width else {
        return Vec::new();
    };
    let mut lines = vec![String::new(), "keys:".to_owned()];

    for (key, counters) in rows {
        let failed = if truthy(counters.get("lastError")) {
            format!(
                "  last error {}: {}",
                ago(counters.get("lastErrorAtMs"), now_ms),
                text_or(counters.get("lastError"), "")
            )
        } else {
            String::new()
        };
        let state = if truthy(counters.get("inFlight")) {
            "in flight"
        } else {
            "idle"
        };

        lines.push(format!(
            "  {key:<width$}  hits {}  misses {}  {state}  fetched {}{failed}",
            count(counters.get("hits")),
            count(counters.get("misses")),
            ago(counters.get("atMs"), now_ms),
        ));
    }
    lines
}

fn head_lines(status: &Value) -> Vec<String> {
    let rate = status.get("rateLimit");
    let rate_line = if truthy(rate.and_then(|rate| rate.get("paused"))) {
        format!(
            "gh: {}",
            text_or(
                rate.and_then(|rate| rate.get("message")),
                "paused by a GitHub rate limit"
            )
        )
    } else if truthy(rate.and_then(|rate| rate.get("trips"))) {
        format!(
            "gh: ok (rate limit hit {}x)",
            count(rate.and_then(|rate| rate.get("trips")))
        )
    } else {
        "gh: ok".to_owned()
    };
    let draining = if truthy(status.get("draining")) {
        "  draining"
    } else {
        ""
    };

    let mut lines = vec![
        format!(
            "overbridge server {}  pid {}  up {}{draining}  subscribers {}",
            text_or(status.get("version"), "?"),
            text_or(status.get("pid"), "?"),
            duration(whole(status.get("uptimeMs"))),
            count(status.get("subscribers")),
        ),
        rate_line,
        format!(
            "cache: {} hits, {} misses, {} shared, {} fetches, {} in flight, {} queued",
            count(status.get("hits")),
            count(status.get("misses")),
            count(status.get("shared")),
            count(status.get("fetches")),
            count(status.get("inFlight")),
            count(status.get("queued")),
        ),
    ];
    lines.extend(identity_line(status));
    lines
}

/// The executable and start of the daemon, and whether its file was replaced on disk.
fn identity_line(status: &Value) -> Option<String> {
    let exe = status.get("exe")?.as_str()?;
    let replaced = if truthy(status.get("exeReplaced")) {
        "  (replaced on disk: restart it)"
    } else {
        ""
    };
    Some(format!(
        "exe: {exe}  protocol {}{replaced}",
        text_or(status.get("protocol"), "?")
    ))
}

/// The text `overbridge server status` prints.
fn format_status(status: &Value, now_ms: u64) -> String {
    let mut lines = head_lines(status);

    if let Some(bulk) = status.get("ghBulk").filter(|bulk| truthy(Some(bulk))) {
        let left = bulk.get("remaining").map_or_else(String::new, |points| {
            format!(", {} points left", count(Some(points)))
        });

        lines.push(format!(
            "gh bulk: {} calls, {} items, {} points; {} hits, {} stale, {} misses, {} seeded, {} held{left}",
            count(bulk.get("calls")),
            count(bulk.get("items")),
            count(bulk.get("points")),
            count(bulk.get("hits")),
            count(bulk.get("stale")),
            count(bulk.get("misses")),
            count(bulk.get("seeded")),
            count(bulk.get("entries")),
        ));
    }

    if let Some(batch) = status.get("prBatch").filter(|batch| truthy(Some(batch))) {
        lines.push(format!(
            "pr batch: {} calls, {} PRs, {} points",
            count(batch.get("calls")),
            count(batch.get("prs")),
            count(batch.get("points")),
        ));
    }

    if let Some(sweep) = status.get("sweep").filter(|sweep| truthy(Some(sweep))) {
        let running = if truthy(sweep.get("running")) {
            " (running)"
        } else {
            ""
        };
        let failed = if truthy(sweep.get("lastError")) {
            format!(", last error: {}", text_or(sweep.get("lastError"), ""))
        } else {
            String::new()
        };

        lines.push(format!(
            "sweep: {} runs, last {}{running}{failed}",
            count(sweep.get("runs")),
            ago(sweep.get("lastAt"), now_ms),
        ));
    }

    lines.extend(key_lines(status, now_ms));
    lines.join("\n")
}

fn looks_like_server(host: &dyn Host, pid: u32) -> bool {
    host.comm(pid).is_some_and(|comm| {
        let lower = comm.to_lowercase();

        SERVER_NAMES.iter().any(|name| lower.contains(name))
    })
}

/// The daemon to act on. One that answers names its own pid, the only fully trusted one.
/// Otherwise the pid file's process counts while alive and named like ours (a hung daemon answers
/// nothing).
fn find_server(host: &dyn Host) -> Option<u32> {
    if let Some(pid) = host
        .status()
        .and_then(|status| status.get("pid").and_then(Value::as_u64))
        .and_then(|pid| u32::try_from(pid).ok())
    {
        return Some(pid);
    }

    host.pid_file()
        .filter(|pid| host.alive(*pid) && looks_like_server(host, *pid))
}

fn wait_gone(host: &dyn Host, pid: u32, end_ms: u64, step_ms: u64) {
    while host.now_ms() < end_ms && host.alive(pid) {
        host.sleep_ms(step_ms);
    }
}

/// Stop the daemon. SIGTERM lets it finish what runs; after the grace it is killed only with
/// `escalate`, else this reports that it did not stop. Returns whether it is gone.
fn stop_server(host: &dyn Host, escalate: bool, out: &mut dyn Write) -> bool {
    let Some(pid) = find_server(host) else {
        // nothing of ours alive: clear what a crash left behind so the next start is clean
        host.clear_files();
        return true;
    };

    host.mark_stopping(pid);
    host.terminate(pid);
    wait_gone(
        host,
        pid,
        host.now_ms().saturating_add(STOP_GRACE_MS),
        TERM_STEP_MS,
    );

    let gone = if host.alive(pid) {
        if escalate {
            say(out, &format!("server {pid} did not exit. Killing it"));
            host.kill(pid);
            wait_gone(
                host,
                pid,
                host.now_ms().saturating_add(KILL_GRACE_MS),
                KILL_STEP_MS,
            );

            let dead = !host.alive(pid);
            if dead {
                host.clear_files();
            }
            dead
        } else {
            false
        }
    } else {
        true
    };

    // gone, or still up and no longer being stopped: either way the watchdog may act again
    host.clear_stopping();
    gone
}

fn start_and_wait(host: &dyn Host) -> Option<Value> {
    if !host.spawn() {
        return None;
    }
    let end = host.now_ms().saturating_add(START_WAIT_MS);

    while host.now_ms() < end {
        if let Some(status) = host.status() {
            return Some(status);
        }
        if host.start_error().is_some() {
            break;
        }
        host.sleep_ms(START_STEP_MS);
    }
    None
}

/// Run `overbridge server` with the words after it: the exit code, or the usage line to print as `overbridge: <line>`.
///
pub(crate) fn run(host: &dyn Host, args: &[&str], out: &mut dyn Write) -> Result<i32, Refusal> {
    let (action, flags) = args
        .split_first()
        .map_or((None, &[][..]), |(first, rest)| (Some(*first), rest));
    let json = flags.contains(&"--json");
    let force = flags.contains(&"--force");

    match action {
        Some("status") => {
            let Some(status) = host.status() else {
                say(out, "server not running");
                if let Some(why) = host.start_error() {
                    say(out, &format!("last start failed: {why}"));
                }
                return Ok(1);
            };
            let text = if json {
                serde_json::to_string_pretty(&status).unwrap_or_default()
            } else {
                format!(
                    "client {}\n{}",
                    host.client_version(),
                    format_status(&status, host.now_ms())
                )
            };

            say(out, &text);
            Ok(0)
        }
        Some("stop") => {
            let was_up = find_server(host).is_some();

            if !stop_server(host, force, out) {
                say(
                    out,
                    "server did not stop in time. It may be busy. `overbridge server stop --force` kills it",
                );
                return Ok(1);
            }
            say(
                out,
                if was_up {
                    "server stopped"
                } else {
                    "server not running"
                },
            );
            Ok(0)
        }
        Some("restart") => {
            let _stopped = stop_server(host, true, out);

            if let Some(status) = start_and_wait(host) {
                say(
                    out,
                    &format!("server restarted, pid {}", text_or(status.get("pid"), "?")),
                );
                Ok(0)
            } else {
                say(
                    out,
                    "server did not come back. Run `overbridge serve` to see why",
                );
                Ok(1)
            }
        }
        _ => Err(Refusal::ServerUsage),
    }
}

/// Leave a server answering that this client can talk to: start one when none answers, replace an older one. A newer or
/// unrelated build is not this client's to replace.
fn ensure(
    host: &dyn Host,
    client: &BuildId,
    verdict: &Handshake,
    out: &mut dyn Write,
) -> Result<(), String> {
    match verdict {
        Handshake::Match(_) => Ok(()),
        Handshake::Refuse(_) | Handshake::Mismatch(_) => {
            verdict.refusal(client).map_or(Ok(()), Err)
        }
        Handshake::Replace(hello) => {
            if !stop_server(host, false, out) {
                return Err(format!(
                    "the older server ({}) did not stop. Run `overbridge server restart`",
                    hello.id.version
                ));
            }
            start_and_wait(host).map(drop).ok_or_else(|| no_start(host))
        }
        Handshake::NoHello => revive(host, out),
    }
}

/// Start a server where no hello came back. A live holder of the pid file makes a new one exit at once, so one that
/// still answers nothing after the wait is stopped, and a stale pid file is cleared, before the second start.
fn revive(host: &dyn Host, out: &mut dyn Write) -> Result<(), String> {
    // a busy server can miss the short hello timeout and is left alone
    if host.status().is_some() || start_and_wait(host).is_some() {
        return Ok(());
    }
    if host.start_error().is_none() {
        // stopping a hung server takes its whole grace, so say why nothing opens yet
        say(out, "no server is answering. Restarting it");
        let other = host
            .pid_file()
            .filter(|pid| host.alive(*pid) && !host.serves(*pid));
        let cleared = if other.is_some() {
            host.clear_files();
            true
        } else {
            stop_server(host, true, out)
        };
        if cleared && start_and_wait(host).is_some() {
            return Ok(());
        }
    }

    Err(no_start(host))
}

fn no_start(host: &dyn Host) -> String {
    let why = host
        .start_error()
        .map_or_else(String::new, |why| format!(": {why}"));

    format!("the server did not start{why}. Run `overbridge serve` to see why")
}

/// The argv that runs obd in the foreground: obd is the server, and a second one exits at once. `self_cmd` is what obd runs
/// for the watch effects it has no port for and for the actions it serves (`POST /v1/action`, which the review pane and the
/// GUI send human decisions to).
#[must_use]
pub(crate) fn obd_command(bin: &str, self_cmd: &[String]) -> Vec<String> {
    let mut cmd = vec![bin.to_owned(), "--stem".to_owned(), "server".to_owned()];

    for pass in ["usage", "reap", "reclaim", "priority", "tracker"] {
        cmd.extend(["--own-pass".to_owned(), pass.to_owned()]);
    }
    for word in self_cmd {
        cmd.extend(["--watch-arg".to_owned(), word.clone()]);
    }
    for word in self_cmd {
        cmd.extend(["--action-arg".to_owned(), word.clone()]);
    }
    cmd.push("serve".to_owned());
    cmd
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;
    use crate::Hello;

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Mood {
        Down,
        Polite,
        Stubborn,
    }

    /// A daemon that answers while `up`, dies on SIGTERM unless `stubborn`, and always dies on SIGKILL.
    struct Fake {
        up: Cell<bool>,
        stubborn: bool,
        clock: Cell<u64>,
        calls: RefCell<Vec<String>>,
        spawns: bool,
        /// The daemon is up but answers nothing on its socket.
        silent: bool,
        file_pid: Option<u32>,
        name: Option<&'static str>,
        start_error: Option<&'static str>,
        /// A terminated daemon stops being silent for the one started after it.
        healed: Cell<bool>,
    }

    impl Fake {
        fn new(mood: Mood) -> Self {
            Self {
                up: Cell::new(mood != Mood::Down),
                stubborn: mood == Mood::Stubborn,
                clock: Cell::new(0),
                calls: RefCell::new(Vec::new()),
                spawns: true,
                silent: false,
                file_pid: None,
                name: None,
                start_error: None,
                healed: Cell::new(false),
            }
        }

        fn note(&self, call: &str) {
            self.calls.borrow_mut().push(call.to_owned());
        }
    }

    impl Probe for Fake {
        fn status(&self) -> Option<Value> {
            (self.up.get() && (!self.silent || self.healed.get()))
                .then(|| json!({ "pid": 42, "version": "v1" }))
        }
        fn pid_file(&self) -> Option<u32> {
            self.file_pid
        }
        fn alive(&self, _pid: u32) -> bool {
            self.up.get()
        }
        fn comm(&self, _pid: u32) -> Option<String> {
            self.name.map(str::to_owned)
        }
        fn serves(&self, _pid: u32) -> bool {
            self.name != Some("node")
        }
        fn client_version(&self) -> String {
            "v1".to_owned()
        }
    }

    impl Control for Fake {
        fn terminate(&self, _pid: u32) {
            self.note("term");
            if !self.stubborn {
                self.healed.set(true);
                self.up.set(false);
            }
        }
        fn kill(&self, _pid: u32) {
            self.note("kill");
            self.up.set(false);
        }
        fn spawn(&self) -> bool {
            self.note("spawn");
            self.up.set(self.spawns);
            self.spawns
        }
    }

    impl Clock for Fake {
        fn now_ms(&self) -> u64 {
            self.clock.get()
        }
        fn sleep_ms(&self, ms: u64) {
            self.clock.set(self.clock.get().saturating_add(ms));
        }
    }

    impl Marks for Fake {
        fn start_error(&self) -> Option<String> {
            self.start_error.map(str::to_owned)
        }
        fn mark_stopping(&self, _pid: u32) {
            self.note("mark");
        }
        fn clear_stopping(&self) {
            self.note("unmark");
        }
        fn clear_files(&self) {
            self.note("clear");
            self.healed.set(true);
        }
    }

    fn ran(host: &Fake, args: &[&str]) -> (Result<i32, Refusal>, String) {
        let mut out = Vec::new();
        let code = run(host, args, &mut out);

        (code, String::from_utf8(out).unwrap_or_default())
    }

    #[test]
    fn a_hung_daemon_is_found_by_its_pid_file_only_when_it_looks_like_ours() {
        // (up, comm of the pid file's process, calls): a recycled pid must never be signalled
        let cases: [(Mood, Option<&str>, &[&str]); 4] = [
            (Mood::Polite, Some("bun"), &["mark", "term", "unmark"]),
            (Mood::Polite, Some("OBD"), &["mark", "term", "unmark"]),
            (Mood::Polite, Some("bash"), &["clear"]),
            (Mood::Down, Some("bun"), &["clear"]),
        ];

        for (mood, name, calls) in cases {
            let mut host = Fake::new(mood);

            host.silent = true;
            host.file_pid = Some(7);
            host.name = name;
            let (code, _) = ran(&host, &["stop"]);

            let want: Vec<String> = calls.iter().map(|call| (*call).to_owned()).collect();

            assert_eq!((code, host.calls.borrow().clone()), (Ok(0), want));
        }
    }

    #[test]
    fn status_of_a_stopped_server_exits_1() {
        let host = Fake::new(Mood::Down);

        assert_eq!(
            ran(&host, &["status"]),
            (Ok(1), "server not running\n".to_owned())
        );
    }

    #[test]
    fn status_of_a_down_server_names_the_failed_start() {
        let mut host = Fake::new(Mood::Down);
        host.start_error = Some("obd exited 1");

        assert_eq!(
            ran(&host, &["status"]),
            (
                Ok(1),
                "server not running\nlast start failed: obd exited 1\n".to_owned()
            )
        );
    }

    #[test]
    fn stop_a_running_server_marks_signals_and_unmarks() {
        let host = Fake::new(Mood::Polite);

        assert_eq!(
            ran(&host, &["stop"]),
            (Ok(0), "server stopped\n".to_owned())
        );
        assert_eq!(*host.calls.borrow(), ["mark", "term", "unmark"]);
    }

    #[test]
    fn stop_with_nothing_running_clears_the_leftovers() {
        let host = Fake::new(Mood::Down);

        assert_eq!(
            ran(&host, &["stop"]),
            (Ok(0), "server not running\n".to_owned())
        );
        assert_eq!(*host.calls.borrow(), ["clear"]);
    }

    #[test]
    fn a_stubborn_server_needs_force() {
        let polite = Fake::new(Mood::Stubborn);
        let (code, text) = ran(&polite, &["stop"]);

        assert_eq!(code, Ok(1));
        assert_eq!(
            text,
            "server did not stop in time. It may be busy. `overbridge server stop --force` kills it\n"
        );
        assert_eq!(polite.clock.get(), 15_000);

        let forced = Fake::new(Mood::Stubborn);

        assert_eq!(
            ran(&forced, &["stop", "--force"]),
            (
                Ok(0),
                "server 42 did not exit. Killing it\nserver stopped\n".to_owned()
            )
        );
        assert_eq!(
            *forced.calls.borrow(),
            ["mark", "term", "kill", "clear", "unmark"]
        );
    }

    #[test]
    fn a_window_gets_a_server_it_can_talk_to() {
        let hello = || Hello::parse(r#"{"version":"v1"}"#).expect("hello");
        let client = BuildId {
            version: "v1".to_owned(),
            build_time: None,
        };
        let hung = || Fake {
            silent: true,
            file_pid: Some(42),
            name: Some("obd"),
            ..Fake::new(Mood::Polite)
        };
        let broken = || Fake {
            spawns: false,
            start_error: Some("obd: not found"),
            ..Fake::new(Mood::Down)
        };
        let not_started =
            "the server did not start: obd: not found. Run `overbridge serve` to see why";
        let cases: [(Fake, Handshake, &[&str], Option<&str>); 8] = [
            (Fake::new(Mood::Down), Handshake::NoHello, &["spawn"], None),
            (Fake::new(Mood::Polite), Handshake::NoHello, &[], None),
            (
                hung(),
                Handshake::NoHello,
                &["spawn", "mark", "term", "unmark", "spawn"],
                None,
            ),
            (
                Fake {
                    name: Some("node"),
                    ..hung()
                },
                Handshake::NoHello,
                &["spawn", "clear", "spawn"],
                None,
            ),
            (broken(), Handshake::NoHello, &["spawn"], Some(not_started)),
            (
                Fake::new(Mood::Polite),
                Handshake::Replace(hello()),
                &["mark", "term", "unmark", "spawn"],
                None,
            ),
            (
                Fake::new(Mood::Stubborn),
                Handshake::Replace(hello()),
                &["mark", "term", "unmark"],
                Some("the older server (v1) did not stop. Run `overbridge server restart`"),
            ),
            (
                Fake::new(Mood::Polite),
                Handshake::Match(hello()),
                &[],
                None,
            ),
        ];

        for (host, verdict, calls, error) in cases {
            let got = ensure(&host, &client, &verdict, &mut Vec::new());

            assert_eq!(*host.calls.borrow(), calls, "{verdict:?}");
            assert_eq!(got.err().as_deref(), error, "{verdict:?}");
        }
    }

    #[test]
    fn a_newer_server_keeps_the_window_shut_and_is_left_running() {
        let host = Fake::new(Mood::Polite);
        let hello = Hello::parse(r#"{"version":"v2"}"#).expect("hello");
        let client = BuildId {
            version: "v1".to_owned(),
            build_time: None,
        };

        let got = ensure(&host, &client, &Handshake::Refuse(hello), &mut Vec::new());

        assert!(got.is_err_and(|why| why.contains("the running server is v2")));
        assert!(host.calls.borrow().is_empty());
    }

    #[test]
    fn restart_stops_then_waits_for_the_new_server() {
        let host = Fake::new(Mood::Polite);

        assert_eq!(
            ran(&host, &["restart"]),
            (Ok(0), "server restarted, pid 42\n".to_owned())
        );
        assert_eq!(*host.calls.borrow(), ["mark", "term", "unmark", "spawn"]);
    }

    #[test]
    fn restart_that_cannot_start_says_so() {
        let mut host = Fake::new(Mood::Down);
        host.spawns = false;

        assert_eq!(
            ran(&host, &["restart"]),
            (
                Ok(1),
                "server did not come back. Run `overbridge serve` to see why\n".to_owned()
            )
        );
    }

    #[test]
    fn an_unknown_action_is_the_usage_line() {
        let host = Fake::new(Mood::Down);

        assert_eq!(ran(&host, &["bounce"]).0, Err(Refusal::ServerUsage));
        assert_eq!(ran(&host, &[]).0, Err(Refusal::ServerUsage));
    }

    #[test]
    fn status_text_names_the_exe_and_flags_a_replaced_one() {
        let status = json!({ "version": "v2.2.0", "pid": 7, "protocol": 1, "exe": "/nix/store/x/bin/obd", "exeReplaced": true });
        let text = format_status(&status, 0);
        assert!(
            text.contains("exe: /nix/store/x/bin/obd  protocol 1  (replaced on disk: restart it)"),
            "{text}"
        );
        let fresh = json!({ "version": "v2.2.0", "exe": "/x/obd", "exeReplaced": false });
        assert!(format_status(&fresh, 0).contains("exe: /x/obd  protocol ?"));
    }

    #[test]
    fn status_text_lists_the_counters_and_keys() {
        let status = json!({
            "version": "v1.2",
            "pid": 7,
            "uptimeMs": 3_723_000,
            "draining": true,
            "subscribers": 2,
            "hits": 5,
            "misses": 1,
            "rateLimit": { "paused": false, "trips": 3 },
            "ghBulk": { "calls": 4, "remaining": 90 },
            "sweep": { "runs": 2, "lastAt": 3_000, "running": true },
            "keys": {
                "gh:prs": { "hits": 3, "inFlight": true, "atMs": 1_000 },
                "a": { "misses": 2, "lastError": "boom", "lastErrorAtMs": 2_000 },
            },
            "perf": { "keys": { "perf": { "hits": 1 } } },
        });
        let want = [
            "overbridge server v1.2  pid 7  up 1h 2m  draining  subscribers 2",
            "gh: ok (rate limit hit 3x)",
            "cache: 5 hits, 1 misses, 0 shared, 0 fetches, 0 in flight, 0 queued",
            "gh bulk: 4 calls, 0 items, 0 points; 0 hits, 0 stale, 0 misses, 0 seeded, 0 held, 90 points left",
            "sweep: 2 runs, last 1s ago (running)",
            "",
            "keys:",
            "  a       hits 0  misses 2  idle  fetched never  last error 2s ago: boom",
            "  gh:prs  hits 3  misses 0  in flight  fetched 3s ago",
            "  perf    hits 1  misses 0  idle  fetched never",
        ]
        .join("\n");

        assert_eq!(format_status(&status, 4_000), want);
    }

    #[test]
    fn obd_runs_the_passes_the_watch_command_and_the_actions() {
        assert_eq!(
            obd_command("/bin/obd", &["/bin/ob".to_owned()]).join(" "),
            "/bin/obd --stem server --own-pass usage --own-pass reap --own-pass reclaim --own-pass priority --own-pass tracker --watch-arg /bin/ob --action-arg /bin/ob serve"
        );
    }
}
