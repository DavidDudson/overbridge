use std::cell::{Cell, RefCell};

use pretty_assertions::assert_eq;
use rstest::rstest;

use super::*;
use ob_browser::ProfileScope;

/// A machine that spawns pids 100, 101, … and remembers what it was asked.
#[derive(Default)]
struct Fake {
    alive: RefCell<Vec<u32>>,
    next: Cell<u32>,
    spawned: RefCell<Vec<(String, Vec<String>)>>,
    ended: RefCell<Vec<u32>>,
    refuse: Cell<bool>,
    socks: Option<PathBuf>,
}

impl Machine for Fake {
    fn alive(&self, pid: u32) -> bool {
        self.alive.borrow().contains(&pid)
    }

    fn spawn(&self, program: &str, args: &[String]) -> Result<u32, ProcessError> {
        if self.refuse.get() {
            return Err(ProcessError("no such file".to_owned()));
        }
        let pid = self.next.get().saturating_add(100);

        self.next.set(pid.saturating_sub(99));
        self.alive.borrow_mut().push(pid);
        self.spawned
            .borrow_mut()
            .push((program.to_owned(), args.to_vec()));

        Ok(pid)
    }

    fn terminate(&self, pid: u32) {
        self.alive.borrow_mut().retain(|part| *part != pid);
        self.ended.borrow_mut().push(pid);
    }

    fn now_ms(&self) -> u64 {
        7
    }

    fn exe(&self) -> String {
        "/bin/ob".to_owned()
    }

    fn socket_dir(&self) -> PathBuf {
        self.socks
            .clone()
            .unwrap_or_else(|| PathBuf::from("/socks"))
    }
}

struct World {
    dir: tempfile::TempDir,
    env: Env,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let env = Env {
        root: dir.path().to_path_buf(),
        cwd: dir.path().to_path_buf(),
        name: Some("ws1".into()),
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };

    World { dir, env }
}

fn go(
    world: &World,
    machine: &Fake,
    config: BrowserConfig,
    action: &Action<'_>,
    headless: bool,
) -> (Exit, String, String) {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = exec(
        machine,
        &Target {
            env: &world.env,
            ws: "ws1",
            repo: "app",
            config,
            program: "chromium",
            drive: true,
        },
        action,
        headless,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    (
        exit,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

fn code(exit: Exit) -> Option<i32> {
    match exit {
        Exit::Code(value) => Some(value),
        Exit::Fallback => None,
    }
}

#[test]
fn open_starts_the_browser_with_the_spec_and_records_its_pid() {
    let world = world();
    let machine = Fake::default();
    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("http://localhost:3000/"),
        true,
    );
    let profile = world.dir.path().join(".overbridge/browser/app/ws1");

    assert_eq!(code(exit), Some(0));
    assert_eq!(
        machine.spawned.borrow().as_slice(),
        [(
            "/bin/ob".to_owned(),
            vec![
                "browser".to_owned(),
                "hold".to_owned(),
                "--socket".to_owned(),
                "/socks/app@ws1.sock".to_owned(),
                "--".to_owned(),
                "chromium".to_owned(),
                "--app=http://localhost:3000/".to_owned(),
                "--class=overbridge-browser-ws1".to_owned(),
                format!("--user-data-dir={}", profile.display()),
                "--no-first-run".to_owned(),
                "--no-default-browser-check".to_owned(),
                "--headless=new".to_owned(),
                "--remote-debugging-pipe".to_owned(),
            ]
        )]
    );
    assert_eq!(
        read_record(&world.env.root, "ws1", "app", RECORD_ID).map(|record| record.pid),
        Some(100)
    );
    assert_eq!(err.contains("opened the browser (pid 100)"), true);
    assert_eq!(profile.is_dir(), true);
}

#[test]
fn a_second_open_does_not_start_another_browser() {
    let world = world();
    let machine = Fake::default();

    go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );
    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );

    assert_eq!(code(exit), Some(0));
    assert_eq!(machine.spawned.borrow().len(), 1);
    assert_eq!(err, "the browser is already open (pid 100)\n");
}

#[test]
fn a_browser_the_window_holds_is_left_on_its_socket() {
    let world = world();
    let socks = tempfile::tempdir().unwrap();
    let _window =
        std::os::unix::net::UnixListener::bind(socks.path().join("app@ws1.sock")).unwrap();
    let machine = Fake {
        socks: Some(socks.path().to_path_buf()),
        ..Fake::default()
    };

    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        true,
    );

    assert_eq!(code(exit), Some(0));
    assert_eq!(machine.spawned.borrow().len(), 0);
    assert_eq!(err, "the browser is already open in the window\n");
}

#[test]
fn close_leaves_the_windows_browser_its_socket() {
    let world = world();
    let socks = tempfile::tempdir().unwrap();
    let socket = socks.path().join("app@ws1.sock");
    let _window = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let machine = Fake {
        socks: Some(socks.path().to_path_buf()),
        ..Fake::default()
    };

    let (_exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Close,
        true,
    );

    assert_eq!(socket.exists(), true);
    assert_eq!(err, "the browser is open in the window, which closes it\n");
}

#[test]
fn a_record_of_a_dead_browser_is_replaced_by_a_new_one() {
    let world = world();
    let machine = Fake::default();

    go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );
    machine.alive.borrow_mut().clear();
    go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );

    assert_eq!(machine.spawned.borrow().len(), 2);
    assert_eq!(
        read_record(&world.env.root, "ws1", "app", RECORD_ID).map(|record| record.pid),
        Some(101)
    );
}

#[test]
fn mode_off_refuses_to_open_and_starts_nothing() {
    let world = world();
    let machine = Fake::default();
    let config = BrowserConfig {
        mode: BrowserMode::Off,
        ..BrowserConfig::default()
    };
    let (exit, _out, err) = go(
        &world,
        &machine,
        config,
        &Action::Open("about:blank"),
        false,
    );

    assert_eq!(code(exit), Some(1));
    assert_eq!(machine.spawned.borrow().len(), 0);
    assert_eq!(
        err,
        "overbridge: the browser is off for app (browser.mode: off in its overbridge.yml)\n"
    );
}

#[test]
fn a_browser_that_does_not_start_leaves_no_record() {
    let world = world();
    let machine = Fake::default();

    machine.refuse.set(true);
    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );

    assert_eq!(code(exit), Some(1));
    assert_eq!(err, "overbridge: browser did not start: no such file\n");
    assert_eq!(
        read_record(&world.env.root, "ws1", "app", RECORD_ID).is_none(),
        true
    );
}

#[test]
fn the_repo_profile_scope_shares_one_profile_across_workspaces() {
    let world = world();
    let machine = Fake::default();
    let config = BrowserConfig {
        profile: ProfileScope::Repo,
        ..BrowserConfig::default()
    };

    go(
        &world,
        &machine,
        config,
        &Action::Open("about:blank"),
        false,
    );

    assert_eq!(
        world.dir.path().join(".overbridge/browser/app").is_dir(),
        true
    );
    assert_eq!(
        world
            .dir
            .path()
            .join(".overbridge/browser/app/ws1")
            .exists(),
        false
    );
}

#[test]
fn close_ends_the_group_and_removes_the_record() {
    let world = world();
    let machine = Fake::default();

    go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Open("about:blank"),
        false,
    );
    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Close,
        false,
    );

    assert_eq!(code(exit), Some(0));
    assert_eq!(machine.ended.borrow().as_slice(), [100]);
    assert_eq!(err.ends_with("closed the browser (pid 100)\n"), true);
    assert_eq!(
        read_record(&world.env.root, "ws1", "app", RECORD_ID).is_none(),
        true
    );
}

#[test]
fn close_with_nothing_open_says_so_and_ends_nothing() {
    let world = world();
    let machine = Fake::default();
    let (exit, _out, err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Close,
        false,
    );

    assert_eq!(code(exit), Some(0));
    assert_eq!(machine.ended.borrow().len(), 0);
    assert_eq!(err, "the browser is not open\n");
}

#[rstest]
#[case::closed(false, "app: closed (mode manual)\n")]
#[case::open(true, "app: open (pid 100) (mode manual)\n")]
fn status_reports_the_browser(#[case] opened: bool, #[case] want: &str) {
    let world = world();
    let machine = Fake::default();

    if opened {
        go(
            &world,
            &machine,
            BrowserConfig::default(),
            &Action::Open("about:blank"),
            false,
        );
    }
    let (exit, out, _err) = go(
        &world,
        &machine,
        BrowserConfig::default(),
        &Action::Status,
        false,
    );

    assert_eq!(code(exit), Some(0));
    assert_eq!(out, want);
}

#[rstest]
#[case(&[], Some(Action::Status))]
#[case(&["status"], Some(Action::Status))]
#[case(&["close"], Some(Action::Close))]
#[case(&["mcp"], Some(Action::Mcp))]
#[case(&["open"], Some(Action::Open("about:blank")))]
#[case(&["open", "http://x/"], Some(Action::Open("http://x/")))]
#[case(&["open", "a", "b"], None)]
#[case(&["restart"], None)]
#[case(&["--nope"], None)]
fn parse_reads_the_words(#[case] words: &[&str], #[case] want: Option<Action<'_>>) {
    assert_eq!(parse(words).map(|args| args.action), want);
}

fn target<'a>(world: &'a World, program: &'a str) -> Target<'a> {
    Target {
        env: &world.env,
        ws: "ws1",
        repo: "app",
        config: BrowserConfig::default(),
        program,
        drive: true,
    }
}

#[test]
fn mcp_without_an_open_panel_says_so_and_starts_nothing() {
    let world = world();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = hold_cmd::mcp(
        &Fake::default(),
        &target(&world, "chromium"),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(code(exit), Some(1));
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "overbridge: the browser panel is not open for ws1 (/socks/app@ws1.sock is missing). The user opens it first\n"
    );
}

#[test]
fn the_wrapper_points_the_browsers_pipe_fds_at_the_relay() {
    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("app@ws1.sock");
    let path = hold_cmd::wrapper(&Fake::default(), &socket).unwrap();

    assert_eq!(path, dir.path().join("app@ws1.attach"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        format!(
            "#!/bin/sh\nexec '/bin/ob' browser attach --socket '{}' <&3 >&4\n",
            socket.display()
        )
    );
}

#[test]
fn the_wrapper_refuses_a_path_with_a_quote() {
    let socket = PathBuf::from("/tmp/it's/app@ws1.sock");

    assert_eq!(
        hold_cmd::wrapper(&Fake::default(), &socket).map_err(|Fail(text)| text),
        Err("a path with a quote or a newline cannot be used".to_owned())
    );
}

#[test]
fn hold_serves_the_browsers_pipe_on_the_socket_until_it_exits() {
    use std::io::{Read as _, Write as _};
    use std::os::unix::net::UnixStream;

    let dir = tempfile::tempdir().unwrap();
    let socket = dir.path().join("app@ws1.sock");
    let path = socket.display().to_string();
    // the stand-in browser gives the client its session, answers the client's request and exits
    let script = "head -c1 <&3 >/dev/null; \
                  printf '{\"id\":1,\"result\":{\"sessionId\":\"A\"}}\\0' >&4; \
                  grep -qz '\"method\":\"x\"' <&3; \
                  printf '{\"id\":1,\"sessionId\":\"A\"}\\0' >&4";
    let holder = std::thread::spawn(move || {
        let (mut out, mut err) = (Vec::new(), Vec::new());

        hold_cmd::hold(
            &[
                "--socket",
                &path,
                "--",
                "sh",
                "-c",
                script,
                "stub",
                "--remote-debugging-pipe",
            ],
            &mut Io {
                now_ms: 0,
                out: &mut out,
                err: &mut err,
            },
        )
    });

    // the socket appears once the holder is bound
    let mut client = loop {
        if let Ok(stream) = UnixStream::connect(&socket) {
            break stream;
        }
        std::thread::yield_now();
    };
    let mut answer = [0_u8; 9];

    client.write_all(b"{\"method\":\"x\"}\0").unwrap();
    client.read_exact(&mut answer).unwrap();

    assert_eq!(&answer, b"{\"id\":1}\0");
    assert_eq!(code(holder.join().unwrap()), Some(0));
    assert_eq!(socket.exists(), false);
}

#[test]
fn open_without_the_guard_rule_starts_the_browser_with_no_debugging_pipe() {
    let world = world();
    let machine = Fake::default();
    let mut target = target(&world, "chromium");
    target.drive = false;
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let exit = exec(
        &machine,
        &target,
        &Action::Open("about:blank"),
        true,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );
    let spawned = machine.spawned.borrow();

    assert_eq!(code(exit), Some(0));
    assert_eq!(spawned.len(), 1);
    assert_eq!(spawned[0].0, "chromium");
    assert_eq!(
        spawned[0]
            .1
            .iter()
            .any(|word| word.contains("remote-debugging")),
        false
    );
}

#[test]
fn mcp_is_refused_while_the_guard_rule_is_off() {
    let world = world();
    let mut target = target(&world, "chromium");
    target.drive = false;
    let (mut out, mut err) = (Vec::new(), Vec::new());

    let exit = hold_cmd::mcp(
        &Fake::default(),
        &target,
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );

    assert_eq!(code(exit), Some(1));
    assert_eq!(
        String::from_utf8(err).unwrap(),
        "overbridge: driving the browser panel is off. The root config.yml needs `guard.browser-mcp: true`\n"
    );
}
