//! `start` over a real bare clone, fixture root, fake `gh` and obd: new and existing workspaces, re-bind, `--task`, `--stack`, refused-claim rollback.

mod common;

use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use ob_life::SocketApi;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

type Log = Arc<Mutex<Vec<(String, String)>>>;

/// An obd that starts any workspace's agent and records each ask: a suffixed task name is not known up front.
struct AnyObd {
    api: SocketApi,
    asked: Log,
    sock: std::path::PathBuf,
}

/// Record one request and answer 200.
fn answer(stream: UnixStream, log: &Mutex<Vec<(String, String)>>) {
    let mut reader = BufReader::new(stream);
    let mut head = String::new();
    drop(reader.read_line(&mut head));
    let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0_usize;
    let mut line = String::new();

    while reader.read_line(&mut line).is_ok_and(|read| read > 0) && !line.trim().is_empty() {
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().unwrap_or(0);
        }
        line.clear();
    }
    let mut body = vec![0_u8; length];
    drop(reader.read_exact(&mut body));

    if path.starts_with("/agent/ensure/") {
        log.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((path, String::from_utf8_lossy(&body).into_owned()));
    }
    drop(
        reader
            .get_mut()
            .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}"),
    );
}

impl AnyObd {
    fn start() -> std::io::Result<Self> {
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let sock = std::path::PathBuf::from(format!(
            "/tmp/ob-st-{}-{}.sock",
            std::process::id(),
            SERIAL.fetch_add(1, Ordering::Relaxed)
        ));
        drop(std::fs::remove_file(&sock));
        let listener = UnixListener::bind(&sock)?;
        let asked = Log::default();
        let log = Arc::clone(&asked);

        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                answer(stream, &log);
            }
        });

        Ok(Self {
            api: SocketApi::new(sock.clone(), Vec::new()),
            asked,
            sock,
        })
    }

    /// Every agent start asked for, as (path, body), in order.
    fn asked(&self) -> Vec<(String, String)> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl Drop for AnyObd {
    fn drop(&mut self) {
        drop(std::fs::remove_file(&self.sock));
    }
}

fn ensured(ws: &str, body: &str) -> (String, String) {
    (format!("/agent/ensure/{ws}"), body.to_owned())
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn start(world: &World, obd: &AnyObd, bound: Option<&str>, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["start"];
    all.extend_from_slice(words);

    drive_with(
        world,
        bound,
        &args(&all),
        Opts {
            extra: &[
                ("HOME", home.as_str()),
                ("XDG_CACHE_HOME", "/nonexistent"),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
                ("OVERBRIDGE_PACKAGE", package.as_str()),
                ("PATH", path.as_str()),
            ],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

#[test]
fn a_start_with_no_server_claims_nothing() -> Res<()> {
    let world = world("start")?;
    let root = world.root.to_string_lossy().into_owned();
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let ran = drive(
        &world,
        None,
        &args(&["start", "app", "5"]),
        &[("PATH", path.as_str())],
    )?;

    assert_eq!(ran.code, 1, "{}", ran.err);
    assert!(!world.root.join("gh-app-5").exists());
    assert!(!state(&world)?["workspaces"]["gh-app-5"].is_object());

    Ok(())
}

#[test]
fn a_new_item_gets_a_workspace_a_claimed_branch_and_its_agent() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("start")?;

    let ran = start(&world, &obd, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "gh-app-5"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing"}})
    );
    assert!(world.root.join("gh-app-5/app/.git").exists());
    assert_eq!(
        obd.asked(),
        [ensured(
            "gh-app-5",
            r#"{"prompt":"/loop-item 5","resume":false}"#
        )]
    );

    Ok(())
}

#[test]
fn an_item_with_a_workspace_gets_that_workspaces_agent_started() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startheld")?;

    let ran = start(&world, &obd, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "w9"), "{}", ran.err);
    assert!(ran.err.contains("5 is in w9"), "{}", ran.err);
    assert_eq!(
        obd.asked(),
        [ensured("w9", r#"{"prompt":"/loop-item 5","resume":false}"#)]
    );

    Ok(())
}

#[test]
fn here_rebinds_a_task_branch_in_place_carrying_its_work() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startrebind")?;
    let tree = world.root.join("w9/app");

    let ran = start(&world, &obd, Some("w9"), &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "w9"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["w9"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing", "reboundFrom": {"branch": "task/spike"}}})
    );
    assert!(tree.join("wip.txt").is_file());
    let log = std::process::Command::new("git")
        .arg("-C")
        .arg(&tree)
        .args(["log", "--format=%s", "-n", "1"])
        .output()?;
    assert_eq!(String::from_utf8(log.stdout)?.trim(), "spike");
    assert!(tree.join("spike.txt").is_file());
    assert_eq!(obd.asked(), []);

    Ok(())
}

#[test]
fn a_refused_claim_leaves_no_workspace_behind() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startremoving")?;

    let ran = start(&world, &obd, None, &["app", "5"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.contains(
            "overbridge: app 5-fix-the-thing (or its stack or issue) is claimed by workspace w9"
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["gh-app-5"].is_null());
    assert!(!world.root.join("gh-app-5").exists());
    // a creation that was undone does not use the name up
    let used = std::fs::read_to_string(world.root.join(".overbridge/ws-names"))?;
    assert!(!used.lines().any(|name| name == "gh-app-5"), "{used}");
    assert_eq!(obd.asked(), []);

    Ok(())
}

#[test]
fn a_task_gets_a_workspace_on_its_own_branch_and_its_agent() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("start")?;

    let ran = start(
        &world,
        &obd,
        None,
        &["app", "--task", "spike", "--prompt", "file the ticket"],
    )?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "spike"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["spike"]["repos"],
        json!({"app": {"branch": "task/spike"}})
    );
    assert!(world.root.join("spike/app/.git").exists());
    let first = ensured("spike", r#"{"prompt":"file the ticket","resume":false}"#);
    assert_eq!(obd.asked(), std::slice::from_ref(&first));

    let again = start(
        &world,
        &obd,
        None,
        &["app", "--task", "spike", "--prompt", "again"],
    )?;

    assert_eq!(
        (again.code, again.out.as_str()),
        (0, "spike"),
        "{}",
        again.err
    );
    assert!(again.err.contains("spike already exists"), "{}", again.err);
    assert_eq!(
        obd.asked(),
        [
            first,
            ensured("spike", r#"{"prompt":"again","resume":false}"#)
        ]
    );

    Ok(())
}

/// Run `git branch` with `words` on the fixture's bare clone.
fn branch(world: &World, words: &[&str]) -> Res<()> {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .arg("branch")
        .args(words)
        .status()?;
    assert!(ran.success(), "git branch {words:?}");

    Ok(())
}

fn remove(world: &World, name: &str) -> Res<()> {
    let ran = drive(world, None, &args(&["rm", name, "--force"]), &[])?;
    assert_eq!(ran.code, 0, "{}", ran.err);

    Ok(())
}

const SPIKE: [&str; 5] = ["app", "--task", "spike", "--prompt", "x"];

#[test]
fn a_leftover_branch_gives_the_task_a_suffixed_name_it_keeps() -> Res<()> {
    let obd = AnyObd::start()?;
    // `task/spike` is a branch here, and no workspace claims it any more
    let world = world("startconflict")?;
    branch(&world, &["task/spike", "main"])?;

    let first = start(&world, &obd, None, &SPIKE)?;
    let held = first.out.clone();
    assert!(held.starts_with("spike-"), "{held}: {}", first.err);
    assert_eq!(
        state(&world)?["workspaces"][held.as_str()]["repos"],
        json!({"app": {"branch": format!("task/{held}")}})
    );
    // the leftover goes away while the workspace lives: the task is still in it
    branch(&world, &["-D", "task/spike"])?;
    let again = start(&world, &obd, None, &SPIKE)?;
    assert_eq!(again.out, held, "{}", again.err);

    Ok(())
}

#[test]
fn a_removed_workspace_gives_the_task_a_new_name() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("start")?;

    let first = start(&world, &obd, None, &SPIKE)?;
    assert_eq!(first.out, "spike", "{}", first.err);
    remove(&world, "spike")?;
    let second = start(&world, &obd, None, &SPIKE)?;
    assert!(second.out.starts_with("spike-"), "{}", second.err);

    Ok(())
}

#[test]
fn a_task_branch_held_elsewhere_leaves_no_workspace_behind() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startclaimed")?;

    let ran = start(
        &world,
        &obd,
        None,
        &["app", "--task", "spike", "--prompt", "x"],
    )?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.ends_with(
            "overbridge: app task/spike (or its stack or issue) is claimed by workspace w9"
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["spike"].is_null());
    assert!(!world.root.join("spike").exists());
    assert_eq!(obd.asked(), []);

    Ok(())
}

/// What `git` prints for `args` in `dir`, or none when it fails.
fn git(dir: &std::path::Path, args: &[&str]) -> Res<Option<String>> {
    let ran = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;

    Ok(ran
        .status
        .success()
        .then(|| String::from_utf8_lossy(&ran.stdout).trim().to_owned()))
}

#[test]
fn a_stack_gets_one_workspace_on_its_bottom_branch_with_every_layer() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("start")?;
    let tree = world.root.join("gh-app-5-stack/app");

    let ran = start(&world, &obd, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, "gh-app-5-stack"),
        "{}",
        ran.err
    );
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5-stack"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing"}})
    );
    assert_eq!(
        git(&tree, &["branch", "--show-current"])?.as_deref(),
        Some("5-fix-the-thing")
    );
    assert!(git(&tree, &["rev-parse", "--verify", "6-add-more-things"])?.is_some());
    let catalog = std::fs::read_to_string(world.root.join(".bare/app.git/gh-stack"))?;
    assert_eq!(
        serde_json::from_str::<Value>(&catalog)?["stacks"][0]["branches"],
        json!([{"branch": "5-fix-the-thing"}, {"branch": "6-add-more-things"}])
    );
    assert_eq!(
        obd.asked(),
        [ensured(
            "gh-app-5-stack",
            r#"{"prompt":"/loop-item 5. This workspace holds a gh stack of 2 layers, bottom first: 1. 5 (5-fix-the-thing); 2. 6 (6-add-more-things). You start on layer 1. Move up with 'gh stack up' and run 'overbridge pr app' after each move.","resume":false}"#
        )]
    );

    Ok(())
}

#[test]
fn a_stack_that_cannot_be_built_leaves_no_workspace_stack_or_new_branch() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startstackfail")?;
    let bare = world.root.join(".bare/app.git");

    let ran = start(&world, &obd, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err
            .contains("`gh stack init 5-fix-the-thing 6-add-more-things` failed"),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["gh-app-5-stack"].is_null());
    assert!(!world.root.join("gh-app-5-stack").exists());
    assert!(!bare.join("gh-stack").exists());

    for branch in ["5-fix-the-thing", "6-add-more-things"] {
        let found = git(
            &bare,
            &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
        )?;
        assert_eq!(found, None, "{branch} was left behind");
    }
    assert_eq!(obd.asked(), []);

    Ok(())
}

#[test]
fn a_failed_stack_keeps_a_layer_branch_that_already_existed() -> Res<()> {
    let obd = AnyObd::start()?;
    let world = world("startstackfail")?;
    let bare = world.root.join(".bare/app.git");
    let made = git(&bare, &["branch", "6-add-more-things", "HEAD"])?;
    assert!(made.is_some());
    let before = git(&bare, &["rev-parse", "refs/heads/6-add-more-things"])?;
    assert!(before.is_some());

    let ran = start(&world, &obd, None, &["app", "--stack", "5", "6"])?;

    assert_eq!(ran.code, 1, "{}", ran.err);
    assert_eq!(
        git(&bare, &["rev-parse", "refs/heads/6-add-more-things"])?,
        before
    );
    assert_eq!(
        git(
            &bare,
            &["rev-parse", "--verify", "refs/heads/5-fix-the-thing"]
        )?,
        None
    );

    Ok(())
}
