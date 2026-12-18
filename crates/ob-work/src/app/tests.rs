use std::cell::{Cell, RefCell};
use std::path::Path;

use pretty_assertions::assert_eq;
use rstest::rstest;

use serde_json::json;

use super::*;
use ob_apps::{Pace, Probe, Procs, Shell, spec_of};

/// A machine that does what it is told: which pids live, which ports are taken, what the ready check says.
#[derive(Default)]
struct Fake {
    alive: RefCell<Vec<u32>>,
    taken: Vec<u16>,
    ready: Cell<bool>,
    prepare_code: Cell<Option<i32>>,
    next_pid: Cell<u32>,
    ran: RefCell<Vec<String>>,
    slept: Cell<u64>,
    opened: RefCell<Vec<String>>,
    dies: Cell<bool>,
}

impl Procs for Fake {
    fn alive(&self, pid: u32) -> bool {
        self.alive.borrow().contains(&pid)
    }

    fn group_alive(&self, pgid: u32) -> bool {
        self.alive(pgid)
    }

    fn signal_group(&self, pgid: u32, _kill: bool) {
        self.alive.borrow_mut().retain(|part| *part != pgid);
    }
}

impl Probe for Fake {
    fn port_free(&self, port: u16) -> bool {
        !self.taken.contains(&port)
    }

    fn ready(&self, _ready: &Ready, _port: Option<u16>) -> bool {
        self.ready.get()
    }
}

impl Shell for Fake {
    fn run(&self, cmd: &str, _cwd: &Path, _log: Option<&Path>) -> Option<(i32, String)> {
        self.ran.borrow_mut().push(cmd.to_owned());

        Some((self.prepare_code.get().unwrap_or(0), "boom".to_owned()))
    }

    fn spawn(&self, cmd: &str, _cwd: &Path, _log: &Path) -> Option<u32> {
        self.ran.borrow_mut().push(cmd.to_owned());
        let pid = self.next_pid.get().saturating_add(1);

        self.next_pid.set(pid);

        if !self.dies.get() {
            self.alive.borrow_mut().push(pid);
        }

        Some(pid)
    }
}

impl Pace for Fake {
    fn sleep_ms(&self, ms: u64) {
        self.slept.set(self.slept.get().saturating_add(ms));
    }

    fn now_ms(&self) -> u64 {
        1_000
    }

    fn open_browser(&self, url: &str) {
        self.opened.borrow_mut().push(url.to_owned());
    }
}

fn spec(ports: &[u16]) -> Spec {
    Spec {
        id: "web".into(),
        dir: ".".into(),
        start: "serve {port}".into(),
        prepare: None,
        stop: None,
        ports: ports.to_vec(),
        open: false,
        ready: Some(Ready::Http("http://localhost:{port}/up".into())),
    }
}

struct World {
    _dir: tempfile::TempDir,
    env: Env,
    found: Found,
    names: Vec<String>,
}

fn world(spec: Spec) -> World {
    let dir = tempfile::tempdir().unwrap();
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: Some("ws1".into()),
    };
    let found = Found {
        repo: "app".into(),
        dir: dir.path().join("ws1").join("app"),
        spec,
    };

    World {
        _dir: dir,
        env,
        found,
        names: vec!["ws1".into(), "ws2".into()],
    }
}

fn go(
    world: &World,
    host: &Fake,
    no_wait: bool,
    func: impl Fn(&Ctx<'_>, &Found, &mut Io<'_>) -> Done,
) -> (Result<(), String>, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let rec = func(
        &Ctx {
            env: &world.env,
            host,
            workspaces: &world.names,
            ws: "ws1",
            no_wait,
        },
        &world.found,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    (
        rec.map_err(|Fail(msg)| msg),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[test]
fn start_takes_the_first_free_port_and_writes_the_record() {
    let world = world(spec(&[3000, 3001]));
    let host = Fake {
        taken: vec![3000],
        ready: Cell::new(true),
        ..Fake::default()
    };
    let (rec, said) = go(&world, &host, false, start);

    assert_eq!(rec, Ok(()));
    assert_eq!(host.ran.borrow().as_slice(), ["serve 3001"]);
    assert_eq!(
        std::fs::read_to_string(record_path(&world.env.root, "ws1", "app", "web"))
            .unwrap_or_default(),
        "{\"pid\":1,\"startedAtMs\":1000,\"port\":3001}\n"
    );
    assert_eq!(
        said,
        format!(
            "started web (pid 1, port 3001); log: {}\nweb is ready at http://localhost:3001/up\n",
            log_path(&world.env.root, "ws1", "app", "web").display()
        )
    );
}

#[test]
fn a_port_a_workspace_holds_is_skipped_and_an_empty_pool_names_who_holds_it() {
    let world = world(spec(&[3000]));
    let host = Fake {
        ready: Cell::new(true),
        ..Fake::default()
    };

    host.alive.borrow_mut().push(77);
    std::fs::create_dir_all(apps_dir(&world.env.root, "ws2", "app")).unwrap_or_default();
    assert!(write_record(
        &world.env.root,
        "ws2",
        "app",
        "web",
        &Record {
            pid: 77,
            port: Some(3000),
            started_at_ms: 1,
        },
    ));
    let (rec, _) = go(&world, &host, false, start);

    assert_eq!(
        rec,
        Err("no free port for web (3000): held by ws2:3000".to_owned())
    );
    assert_eq!(host.ran.borrow().len(), 0);
}

#[test]
fn an_app_that_dies_before_it_is_ready_is_reported_not_waited_for() {
    let world = world(spec(&[]));
    let host = Fake {
        dies: Cell::new(true),
        next_pid: Cell::new(41),
        ..Fake::default()
    };
    let (rec, _) = go(&world, &host, false, start);

    assert_eq!(
        rec,
        Err(format!(
            "web exited before it was ready; see {}",
            log_path(&world.env.root, "ws1", "app", "web").display()
        ))
    );
    assert_eq!(host.slept.get(), 0);
}

#[test]
fn an_app_that_never_answers_gives_up_after_sixty_seconds_and_no_wait_skips_the_check() {
    let world = world(spec(&[]));
    let host = Fake::default();

    assert_eq!(
        go(&world, &host, false, start).0,
        Err("web not ready after 60s".to_owned())
    );
    assert_eq!(host.slept.get(), 60_000);

    let (w2, host2) = (self::world(spec(&[])), Fake::default());

    assert_eq!(go(&w2, &host2, true, start).0, Ok(()));
    assert_eq!(host2.slept.get(), 0);
}

#[test]
fn a_failed_prepare_stops_before_the_app_starts() {
    let mut item = spec(&[]);

    item.prepare = Some("make".into());
    let world = world(item);
    let host = Fake {
        prepare_code: Cell::new(Some(2)),
        ..Fake::default()
    };
    let (rec, _) = go(&world, &host, false, start);

    assert_eq!(
        rec,
        Err(format!(
            "web: prepare failed (exit 2); see {}",
            log_path(&world.env.root, "ws1", "app", "web").display()
        ))
    );
    assert_eq!(host.ran.borrow().as_slice(), ["make"]);
}

#[test]
fn stop_runs_the_stop_command_kills_the_group_and_drops_the_record() {
    let mut item = spec(&[3000]);

    item.stop = Some("down {port}".into());
    let world = world(item);
    let host = Fake::default();

    host.alive.borrow_mut().push(5);
    std::fs::create_dir_all(apps_dir(&world.env.root, "ws1", "app")).unwrap_or_default();
    assert!(write_record(
        &world.env.root,
        "ws1",
        "app",
        "web",
        &Record {
            pid: 5,
            port: Some(3000),
            started_at_ms: 1,
        },
    ));
    let (rec, said) = go(&world, &host, false, stop);

    assert_eq!((rec, said.as_str()), (Ok(()), "stopped web\n"));
    assert_eq!(host.ran.borrow().as_slice(), ["down 3000"]);
    assert_eq!(host.alive.borrow().len(), 0);
    assert!(!record_path(&world.env.root, "ws1", "app", "web").exists());
    assert_eq!(go(&world, &host, false, stop).1, "web is not running\n");
}

#[test]
fn status_words() {
    let world = world(spec(&[3000]));
    let host = Fake::default();
    let phrase = |head: &Fake| describe(&world.env.root, head, "ws1", &world.found);

    assert_eq!(phrase(&host), "app/web: stopped");
    std::fs::create_dir_all(apps_dir(&world.env.root, "ws1", "app")).unwrap_or_default();
    assert!(write_record(
        &world.env.root,
        "ws1",
        "app",
        "web",
        &Record {
            pid: 9,
            port: Some(3000),
            started_at_ms: 1,
        },
    ));
    assert_eq!(phrase(&host), "app/web: exited :3000");
    host.alive.borrow_mut().push(9);
    assert_eq!(phrase(&host), "app/web: starting :3000");
    host.ready.set(true);
    assert_eq!(phrase(&host), "app/web: running :3000");
}

#[rstest]
#[case::pid_zero(0)]
#[case::pid_one(1)]
fn a_record_with_a_pid_a_group_signal_would_misdirect_is_no_record(#[case] pid: u32) {
    let world = world(spec(&[]));

    std::fs::create_dir_all(apps_dir(&world.env.root, "ws1", "app")).unwrap_or_default();
    std::fs::write(
        record_path(&world.env.root, "ws1", "app", "web"),
        format!("{{\"pid\":{pid}}}"),
    )
    .unwrap_or_default();

    assert_eq!(read_record(&world.env.root, "ws1", "app", "web"), None);
}

#[rstest]
#[case::plain(json!({"id":"a","dir":".","start":"s","ports":[1],"open":false,"when":"always"}), true)]
#[case::feature_branch(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"feature-branch"}), false)]
#[case::https_ready(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"always","ready":{"kind":"http","url":"https://x"}}), false)]
fn only_the_apps_this_port_runs_are_taken(#[case] app: Value, #[case] taken: bool) {
    assert_eq!(spec_of(&app).is_some(), taken);
}

#[rstest]
#[case::unknown_flag(&["--bogus"], false)]
#[case::three_words(&["a", "b", "c"], false)]
#[case::flags(&["web", "start", "--no-wait", "--repo", "app"], true)]
fn parse_takes_what_the_ts_command_takes(#[case] args: &[&str], #[case] ok: bool) {
    assert_eq!(parse(args).is_some(), ok);
}
