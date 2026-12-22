//! The real machine: what `ob_apps::System` does with processes, ports and sockets. The rules over a fake machine are tested in `ob-work`.

use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Mutex;
use std::thread;

use ob_apps::{
    Found, Pace, Probe, Procs, Ready, Record, Shell, Spec, Status, System, apps_dir,
    close_browsers, kill_group, kill_recorded, read_record, record_path, status_of, with_port,
    write_record,
};
use pretty_assertions::assert_eq;

/// Tests that bind a port take this, so no other test binds the number one has just freed.
static PORTS: Mutex<()> = Mutex::new(());

/// `System`, except that every wait reaps the finished children first: a child of the test stays a zombie, which keeps its group alive, until someone waits for it.
struct Reaping(System);

impl Procs for Reaping {
    fn alive(&self, pid: u32) -> bool {
        self.0.alive(pid)
    }

    fn group_alive(&self, pgid: u32) -> bool {
        self.0.group_alive(pgid)
    }

    fn signal_group(&self, pgid: u32, kill: bool) {
        self.0.signal_group(pgid, kill);
    }
}

impl Probe for Reaping {
    fn port_free(&self, port: u16) -> bool {
        self.0.port_free(port)
    }

    fn ready(&self, ready: &Ready, port: Option<u16>) -> bool {
        self.0.ready(ready, port)
    }
}

impl Shell for Reaping {
    fn run(&self, cmd: &str, cwd: &Path, log: Option<&Path>) -> Option<(i32, String)> {
        self.0.run(cmd, cwd, log)
    }

    fn spawn(&self, cmd: &str, cwd: &Path, log: &Path) -> Option<u32> {
        self.0.spawn(cmd, cwd, log)
    }
}

impl Pace for Reaping {
    fn sleep_ms(&self, ms: u64) {
        reap();
        self.0.sleep_ms(ms);
    }

    fn now_ms(&self) -> u64 {
        self.0.now_ms()
    }

    fn open_browser(&self, url: &str) {
        self.0.open_browser(url);
    }
}

/// Collect every child of this process that has finished, so none stays a zombie.
fn reap() {
    while let Ok(Some(_)) = rustix::process::wait(rustix::process::WaitOptions::NOHANG) {}
}

/// Wait, up to five seconds of the host's own sleeps, for `done`.
fn until(host: &Reaping, done: impl Fn() -> bool) -> bool {
    for _ in 0..100 {
        if done() {
            return true;
        }
        host.sleep_ms(50);
    }

    done()
}

fn log_in(dir: &Path) -> std::path::PathBuf {
    let log = dir.join("app.log");

    std::fs::write(&log, "").unwrap_or_default();

    log
}

const fn record(pid: u32, port: Option<u16>) -> Record {
    Record {
        pid,
        port,
        started_at_ms: 1,
    }
}

fn found(ready: Option<Ready>) -> Found {
    Found {
        repo: "app".into(),
        dir: "/nowhere".into(),
        spec: Spec {
            id: "web".into(),
            dir: ".".into(),
            start: "serve".into(),
            prepare: None,
            stop: None,
            ports: vec![],
            open: false,
            ready,
            feature_branch: false,
        },
    }
}

fn seed(root: &Path, repo: &str, id: &str, rec: &Record) {
    std::fs::create_dir_all(apps_dir(root, "ws1", repo)).unwrap_or_default();
    assert!(
        write_record(root, "ws1", repo, id, rec),
        "the record is written"
    );
}

#[test]
fn stopping_takes_down_the_whole_process_tree() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let host = Reaping(System);
    let child_pid = dir.path().join("child.pid");
    let script = format!("sleep 60 & echo $! > {}; wait", child_pid.display());
    let leader = host
        .spawn(&script, dir.path(), &log_in(dir.path()))
        .unwrap();

    assert!(until(&host, || child_pid.exists()
        && std::fs::read_to_string(&child_pid)
            .is_ok_and(|text| text.ends_with('\n'))));
    let child: u32 = std::fs::read_to_string(&child_pid)
        .unwrap()
        .trim()
        .parse()
        .unwrap();

    assert!(host.alive(leader) && host.alive(child) && host.group_alive(leader));
    kill_group(&host, leader);
    assert!(until(&host, || !host.alive(child)));
    assert_eq!(host.group_alive(leader), false);
}

#[test]
fn an_app_whose_process_is_gone_reads_as_exited() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let host = Reaping(System);
    let pid = host
        .spawn("exit 3", dir.path(), &log_in(dir.path()))
        .unwrap();

    seed(dir.path(), "app", "web", &record(pid, None));
    assert!(until(&host, || !host.alive(pid)));
    assert_eq!(
        status_of(dir.path(), &host, "ws1", &found(None)),
        Status::Exited
    );
}

#[test]
fn a_record_alone_stops_an_app_and_is_dropped() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let host = Reaping(System);
    let pid = host
        .spawn("sleep 60", dir.path(), &log_in(dir.path()))
        .unwrap();

    seed(dir.path(), "app", "web", &record(pid, Some(3000)));
    assert_eq!(kill_recorded(&host, dir.path(), "ws1", "app", "web"), true);
    assert_eq!(host.alive(pid), false);
    assert_eq!(read_record(dir.path(), "ws1", "app", "web"), None);
    assert_eq!(kill_recorded(&host, dir.path(), "ws1", "app", "web"), false);
}

#[test]
fn closing_browsers_ends_every_repos_panel_and_leaves_apps_alone() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let host = Reaping(System);
    let log = log_in(dir.path());
    let panel_a = host.spawn("sleep 60", dir.path(), &log).unwrap();
    let panel_b = host.spawn("sleep 60", dir.path(), &log).unwrap();
    let app = host.spawn("sleep 60", dir.path(), &log).unwrap();

    seed(dir.path(), "one", "@browser", &record(panel_a, None));
    seed(dir.path(), "two", "@browser", &record(panel_b, None));
    seed(dir.path(), "one", "web", &record(app, None));
    close_browsers(&host, dir.path(), "ws1");

    assert_eq!((host.alive(panel_a), host.alive(panel_b)), (false, false));
    assert_eq!(host.alive(app), true);
    assert_eq!(record_path(dir.path(), "ws1", "one", "web").exists(), true);
    assert_eq!(
        record_path(dir.path(), "ws1", "one", "@browser").exists(),
        false
    );
    kill_recorded(&host, dir.path(), "ws1", "one", "web");
}

#[test]
fn a_port_something_listens_on_is_not_free_and_is_again_once_it_stops() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = System;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();

    assert_eq!(host.port_free(port), false);
    drop(listener);
    assert_eq!(host.port_free(port), true);
}

#[test]
fn an_http_ready_check_counts_any_answer_and_a_tcp_one_a_connection() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let host = System;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = thread::spawn(move || {
        for stream in listener.incoming().take(3) {
            let mut stream: TcpStream = stream.unwrap();
            let mut seen = [0_u8; 64];

            stream.read(&mut seen).unwrap_or_default();
            stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                .unwrap_or_default();
        }
    });
    let http = Ready::Http(["http://127.0.0.1:{", "port}/up"].concat());

    assert_eq!(host.ready(&http, Some(port)), true);
    assert_eq!(host.ready(&Ready::Tcp(None), Some(port)), true);
    assert_eq!(host.ready(&Ready::Tcp(Some(port)), None), true);
    assert_eq!(host.ready(&Ready::Tcp(None), None), false);
    server.join().unwrap();
    assert_eq!(host.ready(&http, Some(port)), false);
    assert_eq!(host.ready(&Ready::Tcp(None), Some(port)), false);
}

#[test]
fn a_live_app_is_starting_until_it_answers_and_running_after() {
    let _held = PORTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let host = System;
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let item = found(Some(Ready::Tcp(None)));

    seed(
        dir.path(),
        "app",
        "web",
        &record(std::process::id(), Some(port)),
    );
    assert_eq!(status_of(dir.path(), &host, "ws1", &item), Status::Running);
    drop(listener);
    assert_eq!(status_of(dir.path(), &host, "ws1", &item), Status::Starting);
}

#[test]
fn every_port_placeholder_is_filled() {
    assert_eq!(
        with_port("serve {port} --also {port}", Some(3001)),
        "serve 3001 --also 3001"
    );
    assert_eq!(with_port("serve {port}", None), "serve ");
}
