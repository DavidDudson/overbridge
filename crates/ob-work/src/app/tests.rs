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
    cwd: Option<std::path::PathBuf>,
}

impl Procs for Fake {
    fn alive(&self, pid: u32) -> bool {
        self.alive.borrow().contains(&pid)
    }

    fn cwd(&self, _pid: u32) -> Option<std::path::PathBuf> {
        self.cwd.clone()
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
        feature_branch: false,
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
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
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
            starter: Starter::Agent,
            no_wait,
            available: &|_| Ok(true),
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
        "{\"pid\":1,\"startedAtMs\":1000,\"port\":3001,\"by\":\"agent\",\"preferred\":3000}\n"
    );
    assert_eq!(
        said,
        format!(
            "started web (pid 1, port 3001); log: {}\nweb is ready at http://localhost:3001/up\n",
            log_path(&world.env.root, "ws1", "app", "web").display()
        )
    );
}

#[rstest]
#[case::agent_shell(None, true, Starter::Agent)]
#[case::user_shell(None, false, Starter::User)]
#[case::action_run_by_a_server_an_agent_started(Some("1"), true, Starter::User)]
#[case::empty_marker(Some(""), true, Starter::Agent)]
fn a_start_is_the_users_unless_an_agent_ran_the_command(
    #[case] local_action: Option<&str>,
    #[case] under_agent: bool,
    #[case] wanted: Starter,
) {
    assert_eq!(starter_of(local_action, || under_agent), wanted);
}

#[test]
fn a_record_reads_back_who_started_it_and_the_preferred_port() {
    let dir = tempfile::tempdir().unwrap();
    let record = Record {
        pid: 9,
        port: Some(3001),
        started_at_ms: 5,
        by: Some(Starter::User),
        preferred: Some(3000),
    };

    std::fs::create_dir_all(apps_dir(dir.path(), "ws1", "app")).unwrap();
    assert!(write_record(dir.path(), "ws1", "app", "web", &record));
    assert_eq!(read_record(dir.path(), "ws1", "app", "web"), Some(record));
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
            by: None,
            preferred: None,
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
fn an_app_running_in_the_explore_tab_holds_its_port_too() {
    let world = world(spec(&[3000, 3001]));
    let host = Fake {
        ready: Cell::new(true),
        ..Fake::default()
    };

    host.alive.borrow_mut().push(77);
    std::fs::create_dir_all(apps_dir(&world.env.root, "@explore", "app")).unwrap_or_default();
    assert!(write_record(
        &world.env.root,
        "@explore",
        "app",
        "web",
        &Record {
            pid: 77,
            port: Some(3000),
            started_at_ms: 1,
            by: None,
            preferred: None,
        },
    ));

    assert_eq!(go(&world, &host, false, start).0, Ok(()));
    assert_eq!(host.ran.borrow().as_slice(), ["serve 3001"]);
}

#[test]
fn a_port_freed_by_stop_is_handed_out_again_and_an_app_without_ports_gets_none() {
    let world = world(spec(&[3000]));
    let host = Fake {
        ready: Cell::new(true),
        ..Fake::default()
    };

    assert_eq!(go(&world, &host, false, start).0, Ok(()));
    assert_eq!(go(&world, &host, false, stop).0, Ok(()));
    assert_eq!(go(&world, &host, false, start).0, Ok(()));
    assert_eq!(host.ran.borrow().as_slice(), ["serve 3000", "serve 3000"]);

    let (bare, bare_host) = (self::world(spec(&[])), Fake::default());

    bare_host.ready.set(true);
    assert_eq!(go(&bare, &bare_host, false, start).0, Ok(()));
    assert_eq!(bare_host.ran.borrow().as_slice(), ["serve "]);
}

#[test]
fn prepare_finishes_before_the_app_starts() {
    let mut item = spec(&[]);

    item.prepare = Some("make".into());
    let world = world(item);
    let host = Fake {
        ready: Cell::new(true),
        ..Fake::default()
    };

    assert_eq!(go(&world, &host, false, start).0, Ok(()));
    assert_eq!(host.ran.borrow().as_slice(), ["make", "serve "]);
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
            by: None,
            preferred: None,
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
            by: None,
            preferred: None,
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
#[case::plain(json!({"id":"a","dir":".","start":"s","ports":[1],"open":false,"when":"always"}), false)]
#[case::feature_branch(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"feature-branch"}), true)]
fn when_feature_branch_marks_the_spec(#[case] app: Value, #[case] feature: bool) {
    assert_eq!(
        spec_of(&app).map(|found| found.feature_branch),
        Some(feature)
    );
}

#[rstest]
#[case::https_ready(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"always","ready":{"kind":"http","url":"https://x"}}), true)]
#[case::ftp_ready(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"always","ready":{"kind":"http","url":"ftp://x"}}), false)]
#[case::odd_when(json!({"id":"a","dir":".","start":"s","ports":[],"open":false,"when":"never"}), false)]
fn only_the_shapes_the_schema_allows_are_apps(#[case] app: Value, #[case] taken: bool) {
    assert_eq!(spec_of(&app).is_some(), taken);
}

/// A root with one workspace `ws1` holding repo `app`, whose `overbridge.yml` is `apps`.
fn root_with(apps: &str) -> (tempfile::TempDir, Env) {
    let dir = tempfile::tempdir().unwrap();
    let meta = dir.path().join(".overbridge");

    std::fs::create_dir_all(&meta).unwrap();
    std::fs::write(
        meta.join("state.json"),
        r#"{"version":1,"workspaces":{"ws1":{"repos":{"app":{},"lib":{}}},"ws2":{}}}"#,
    )
    .unwrap();
    for repo in ["app", "lib"] {
        let tree = dir.path().join("ws1").join(repo);

        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join("overbridge.yml"), apps).unwrap();
    }
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    (dir, env)
}

const WEB: &str = "apps:\n  - id: web\n    start: serve\n    ports: [3000]\n";

fn outcome(env: &Env, args: &[&str]) -> (Exit, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        env,
        &Fake::default(),
        Starter::User,
        args,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    (
        code,
        String::from_utf8_lossy(&out).into_owned(),
        String::from_utf8_lossy(&err).into_owned(),
    )
}

#[rstest]
#[case::no_workspace(&["web"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
#[case::empty_workspace(&["--ws", "", "web"], "overbridge: not inside a workspace. Either cd into one or pass --ws <name>\n")]
#[case::unknown_workspace(&["--ws", "nope"], "overbridge: no workspace 'nope'\n")]
#[case::unknown_flag(&["--ws", "ws1", "--bogus"], "overbridge: Unknown option '--bogus'. To specify a positional argument starting with a '-', place it at the end of the command after '--', as in '-- \"--bogus\"\n")]
#[case::missing_value(&["--ws"], "overbridge: Option '--ws <value>' argument missing\n")]
#[case::no_match(&["--ws", "ws1", "--repo", "app", "api"], "overbridge: no app 'api' in ws1 (apps: web)\n")]
#[case::ambiguous(&["--ws", "ws1", "web"], "overbridge: app 'web' is declared in app and lib; pass --repo\n")]
#[case::usage(&["--ws", "ws1", "--repo", "app", "web", "bogus"], "overbridge: usage: overbridge app [<id> [start|stop|restart|status|log]] [--repo name] [--no-wait]\n")]
fn every_failure_is_worded_here(#[case] args: &[&str], #[case] wanted: &str) {
    let (_dir, env) = root_with(WEB);
    let (code, out, err) = outcome(&env, args);

    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (Exit::Code(1), "", wanted)
    );
}

#[test]
fn the_app_of_a_gone_workspace_is_stopped_from_its_record_alone() {
    let (dir, env) = root_with(WEB);
    let apps = apps_dir(dir.path(), "gone", "app");
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::write(apps.join("web.json"), r#"{"pid":77}"#).unwrap();

    let stop = ["--ws", "gone", "--repo", "app", "web", "stop"];
    assert_eq!(outcome(&env, &stop).2, "overbridge: no workspace 'gone'\n");
    assert!(apps.join("web.json").exists());

    let host = Fake {
        cwd: Some(dir.path().canonicalize().unwrap().join("gone/app")),
        ..Fake::default()
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = run(
        &env,
        &host,
        Starter::User,
        &stop,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(
        (code, String::from_utf8_lossy(&err).as_ref()),
        (Exit::Code(0), "stopped web\n")
    );
    assert!(!apps.join("web.json").exists());
    assert_eq!(outcome(&env, &stop).2, "overbridge: no workspace 'gone'\n");
}

#[test]
fn a_state_file_that_is_not_json_fails_naming_the_file() {
    let (dir, env) = root_with(WEB);

    std::fs::write(dir.path().join(".overbridge").join("state.json"), "{").unwrap();
    let (code, _, err) = outcome(&env, &["--ws", "ws1"]);

    assert_eq!(code, Exit::Code(1));
    assert!(
        err.starts_with("overbridge: state.json: EOF while parsing"),
        "{err}"
    );
}

#[test]
fn a_config_that_cannot_be_read_fails_with_its_refusal() {
    let (dir, env) = root_with(WEB);

    std::fs::write(dir.path().join("config.yml"), "apps: [\n").unwrap();
    let (code, _, err) = outcome(&env, &["--ws", "ws1"]);

    assert_eq!(code, Exit::Code(1));
    assert!(
        err.starts_with("overbridge: ") && err.contains("config.yml"),
        "{err}"
    );
}

#[test]
fn the_list_and_the_status_name_each_app() {
    let (_dir, env) = root_with(WEB);

    assert_eq!(
        outcome(&env, &["--ws", "ws1", "--repo", "lib"]),
        (Exit::Code(0), "lib/web: stopped\n".into(), String::new())
    );
    assert_eq!(
        outcome(&env, &["--ws", "ws1", "--repo", "lib", "web", "status"]).1,
        "lib/web: stopped\n"
    );
}

#[test]
fn a_feature_branch_app_that_cannot_start_here_is_refused_and_listed_with_a_hint() {
    let (_dir, env) = root_with(&format!("{WEB}    when: feature-branch\n"));
    let (code, out, _) = outcome(&env, &["--ws", "ws1", "--repo", "app"]);

    // the worktree is no git repository, so it is on no branch
    assert_eq!(
        (code, out.as_str()),
        (Exit::Code(0), "app/web: stopped (needs a feature branch)\n")
    );
    assert_eq!(
        outcome(&env, &["--ws", "ws1", "--repo", "app", "web", "start"]).2,
        "overbridge: web only runs on a feature branch; app is on its default branch\n"
    );
}

#[test]
fn an_app_of_a_read_only_checkout_starts_and_stops_with_no_workspace_record() {
    let dir = tempfile::tempdir().unwrap();
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let checkout = dir.path().join("@explore").join("app");
    std::fs::create_dir_all(&checkout).unwrap();
    std::fs::write(
        checkout.join("overbridge.yml"),
        "apps:\n  - id: web\n    start: serve\n",
    )
    .unwrap();
    let host = Fake {
        cwd: Some(checkout),
        // a record rejects pid 1
        next_pid: Cell::new(10),
        ..Fake::default()
    };
    let act = |action: &str| {
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let words = [
            "web",
            action,
            "--ws",
            "@explore",
            "--repo",
            "app",
            "--no-wait",
        ];
        let exit = run(
            &env,
            &host,
            Starter::User,
            &words,
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        );

        assert!(
            matches!(exit, Exit::Code(0)),
            "{}",
            String::from_utf8_lossy(&err)
        );
    };

    act("start");
    act("stop");

    assert_eq!(host.ran.borrow().as_slice(), ["serve"]);
    assert_eq!(host.alive.borrow().len(), 0);
}
