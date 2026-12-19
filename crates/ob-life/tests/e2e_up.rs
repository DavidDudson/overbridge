//! `up` against a real tmux server, real git worktrees and a fixture root: it builds the session from the generated script and
//! config, attaches to one that runs, rebuilds it with `--fresh`, refuses inside tmux and stops the processes of gone workspaces.
//!
//! A tmux that cannot attach (the tests have no terminal) fails the attach, so the session it built is what these read.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

const SESSION: &str = "ob";

/// A program for the panes to run in place of overbridge, so none exits and takes its tab with it; the width fits are no-ops.
fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    std::fs::write(
        &path,
        "#!/bin/sh\n[ \"$1\" = widths ] && exit 0\nexec sleep 60\n",
    )?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;

    Ok(path.to_string_lossy().into_owned())
}

fn up(server: &Server, world: &World, words: &[&str], in_session: bool) -> Res<Ran> {
    let mut all = vec!["up"];
    all.extend_from_slice(words);
    let own = fake_self(world)?;
    let root = world.root.to_string_lossy().into_owned();
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let package = package.canonicalize()?.to_string_lossy().into_owned();
    let (home, cache, agy) = (
        format!("{root}/home"),
        format!("{root}/cache"),
        format!("{root}/agy-settings.json"),
    );
    let conf = format!("{root}/.overbridge/tmux.conf");

    drive(
        world,
        None,
        &args(&all),
        &if in_session {
            server.client(SESSION)
        } else {
            server.client_with(SESSION, false, Some(conf))
        },
        &[
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_SESSION", SESSION),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", cache.as_str()),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("OVERBRIDGE_PACKAGE", package.as_str()),
            ("OVERBRIDGE_AGY_SETTINGS", agy.as_str()),
        ],
    )
}

fn old_session(server: &Server) -> Res<()> {
    let made = server.tmux(&[
        "new-session",
        "-d",
        "-s",
        SESSION,
        "-n",
        "old",
        "-x",
        "200",
        "-y",
        "50",
        "cat",
    ]);

    if made.ok {
        Ok(())
    } else {
        Err(format!("tmux could not start: {}", made.stderr).into())
    }
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", SESSION, "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn launch_log(world: &World) -> String {
    std::fs::read_to_string(world.root.join(".overbridge/launch.log")).unwrap_or_default()
}

const BUILT: [&str; 10] = [
    "@root",
    "@work",
    "@prs",
    "@requests",
    "@local-review",
    "@perf",
    "@explore",
    "w1",
    "w2",
    "w3",
];

/// The server started with the generated config: no status bar, and the root-table binding of tab 1.
fn assert_generated_conf(server: &Server) {
    assert_eq!(
        server
            .tmux(&["show-options", "-gv", "status"])
            .stdout
            .trim(),
        "off"
    );
    assert!(
        server
            .tmux(&["list-keys", "-T", "root"])
            .stdout
            .contains("M-1"),
        "the generated bindings are loaded"
    );
}

#[test]
fn a_session_is_built_from_the_script_with_the_server_config() -> Res<()> {
    let server = Server::start("up-create");
    let world = world("up")?;
    let ran = up(&server, &world, &[], false)?;

    assert_eq!(windows(&server), BUILT, "{}", ran.err);
    // the test has no terminal, so tmux's attach fails and the exit code is the attach's
    assert_eq!(ran.code, 1);
    assert_generated_conf(&server);
    assert!(
        launch_log(&world).contains(" tmux ob create pid="),
        "{}",
        launch_log(&world)
    );
    // the scaffold ran for every tab before the session started
    assert!(world.root.join("w1/CLAUDE.md").is_file());
    assert!(world.root.join(".overbridge/layout.tmux").is_file());

    Ok(())
}

#[test]
fn a_running_session_is_attached_not_rebuilt() -> Res<()> {
    let server = Server::start("up-attach");
    old_session(&server)?;
    let world = world("up")?;
    let ran = up(&server, &world, &[], false)?;

    assert_eq!(windows(&server), ["old"]);
    assert_eq!(ran.code, 1);
    assert!(
        ran.err
            .contains("attaching to ob (use `overbridge up --fresh` to rebuild the layout)"),
        "{}",
        ran.err
    );
    assert!(launch_log(&world).contains(" tmux ob attach pid="));

    Ok(())
}

#[test]
fn fresh_kills_the_running_session_and_builds_it_again() -> Res<()> {
    let server = Server::start("up-fresh");
    old_session(&server)?;
    let world = world("up")?;
    let ran = up(&server, &world, &["--fresh"], false)?;

    assert_eq!(windows(&server), BUILT, "{}", ran.err);
    assert_generated_conf(&server);
    assert!(launch_log(&world).contains(" tmux ob fresh pid="));

    Ok(())
}

#[test]
fn inside_tmux_up_refuses_and_writes_nothing() -> Res<()> {
    let server = Server::start("up-inside");
    old_session(&server)?;
    let world = world("up")?;
    let ran = up(&server, &world, &[], true)?;

    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            1,
            "overbridge: already inside tmux; detach first, or open one workspace's tab with `overbridge up <name>`"
        )
    );
    assert_eq!(windows(&server), ["old"]);
    assert!(!world.root.join(".overbridge/layout.tmux").exists());
    assert_eq!(launch_log(&world), "");

    Ok(())
}

#[test]
fn a_name_opens_that_workspaces_tab_from_inside_the_session() -> Res<()> {
    let server = Server::start("up-name");
    old_session(&server)?;
    let world = world("up")?;
    let ran = up(&server, &world, &["w1"], true)?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(windows(&server), ["old", "w1"]);

    Ok(())
}

/// A stand-in process that never outlives its test, whatever fails first.
struct Orphan(std::process::Child);

impl Drop for Orphan {
    fn drop(&mut self) {
        drop(self.0.kill());
        drop(self.0.wait());
    }
}

#[test]
fn the_processes_of_a_gone_workspace_are_stopped_before_the_session_starts() -> Res<()> {
    let server = Server::start("up-reap");
    let world = world("up")?;
    let mut orphan = Orphan(
        std::process::Command::new("sleep")
            .arg("60")
            .env("OVERBRIDGE_ROOT", &world.root)
            .env("OVERBRIDGE_NAME", "ghost")
            .spawn()?,
    );
    let pid = orphan.0.id();
    let ran = up(&server, &world, &[], false)?;
    let stopped = orphan.0.try_wait();

    assert!(
        ran.out
            .contains(&format!("killed 1 process of gone workspace ghost ({pid})")),
        "{}",
        ran.out
    );
    assert!(stopped.is_ok_and(|status| status.is_some_and(|ended| !ended.success())));

    Ok(())
}
