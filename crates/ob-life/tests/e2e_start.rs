//! `start` over a real bare clone, fixture root, fake `gh` and tmux server: the new workspace and its tab, the focused existing one, the in-place
//! re-bind, `--task` and the rollback of a refused claim.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tmux::{Server, args};

/// A program for the panes to run in place of overbridge, so none exits and takes its tab with it.
fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    std::fs::write(&path, "#!/bin/sh\nexec sleep 60\n")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;

    Ok(path.to_string_lossy().into_owned())
}

fn session(server: &Server) -> Res<()> {
    let made = server.tmux(&[
        "new-session",
        "-d",
        "-s",
        "ob",
        "-n",
        "@root",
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

fn start(world: &World, server: &Server, bound: Option<&str>, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let own = fake_self(world)?;
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let agy_settings = format!("{root}/agy-settings.json");
    let path = format!("{root}/bin:{}", std::env::var("PATH").unwrap_or_default());
    let mut all = vec!["start"];
    all.extend_from_slice(words);

    drive(
        world,
        bound,
        &args(&all),
        &server.client("ob"),
        &[
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", "/nonexistent"),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("OVERBRIDGE_PACKAGE", package.as_str()),
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_AGY_SETTINGS", agy_settings.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
            ("PATH", path.as_str()),
        ],
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn active(server: &Server) -> String {
    server
        .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
        .stdout
        .trim()
        .to_owned()
}

#[test]
fn a_new_item_gets_a_workspace_a_claimed_branch_and_a_background_tab() -> Res<()> {
    let server = Server::start("start-new");
    session(&server)?;
    let world = world("start")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "gh-app-5"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["gh-app-5"]["repos"],
        json!({"app": {"branch": "5-fix-the-thing"}})
    );
    assert!(world.root.join("gh-app-5/app/.git").exists());
    assert_eq!(windows(&server), ["@root", "gh-app-5"]);
    assert_eq!(active(&server), "@root");

    Ok(())
}

#[test]
fn an_item_with_a_workspace_gets_its_tab_focused() -> Res<()> {
    let server = Server::start("start-focus");
    session(&server)?;
    let world = world("startheld")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "w9"), "{}", ran.err);
    assert!(ran.err.contains("5 is in w9"), "{}", ran.err);
    assert_eq!(windows(&server), ["@root", "w9"]);
    assert_eq!(active(&server), "w9");

    Ok(())
}

#[test]
fn here_rebinds_a_task_branch_in_place_carrying_its_work() -> Res<()> {
    let server = Server::start("start-rebind");
    session(&server)?;
    let world = world("startrebind")?;
    let tree = world.root.join("w9/app");

    let ran = start(&world, &server, Some("w9"), &["app", "5"])?;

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
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_refused_claim_leaves_no_workspace_behind() -> Res<()> {
    let server = Server::start("start-rollback");
    session(&server)?;
    let world = world("startconflict")?;

    let ran = start(&world, &server, None, &["app", "5"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.ends_with(
            "overbridge: app 5-fix-the-thing (or its stack or issue) is claimed by workspace w9"
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["gh-app-5"].is_null());
    assert!(!world.root.join("gh-app-5").exists());
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_task_gets_a_workspace_on_its_own_branch_and_a_background_tab() -> Res<()> {
    let server = Server::start("start-task");
    session(&server)?;
    let world = world("start")?;

    let ran = start(
        &world,
        &server,
        None,
        &["app", "--task", "spike", "--prompt", "file the ticket"],
    )?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "spike"), "{}", ran.err);
    assert_eq!(
        state(&world)?["workspaces"]["spike"]["repos"],
        json!({"app": {"branch": "task/spike"}})
    );
    assert!(world.root.join("spike/app/.git").exists());
    assert_eq!(windows(&server), ["@root", "spike"]);
    assert_eq!(active(&server), "@root");

    let again = start(
        &world,
        &server,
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
    assert_eq!(active(&server), "spike");

    Ok(())
}

#[test]
fn a_task_branch_held_elsewhere_leaves_no_workspace_behind() -> Res<()> {
    let server = Server::start("start-task-rollback");
    session(&server)?;
    let world = world("startrebind")?;

    let ran = start(
        &world,
        &server,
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
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}
