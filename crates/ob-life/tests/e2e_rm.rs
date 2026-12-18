//! `rm` against a real tmux server, real git worktrees and a real process: the tab closes, the worktrees and state go, what runs as the
//! workspace stops, and a refusal or a failure leaves what it says it leaves.

mod common;
mod tmux;

use std::os::unix::process::ExitStatusExt as _;
use std::process::{Child, Command, Stdio};

use common::{Ran, Res, World, drive, world};
use ob_life::{RemoveError, RemoveIo, remove_workspace};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

fn session(server: &Server, tabs: &[&str]) -> Res<()> {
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

    if !made.ok {
        return Err(format!("tmux could not start: {}", made.stderr).into());
    }

    for tab in tabs {
        let opened = server.tmux(&["new-window", "-d", "-t", "ob", "-n", tab, "cat"]);

        assert!(opened.ok, "{}", opened.stderr);
    }

    Ok(())
}

fn run(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    drive(world, None, &args(words), &server.client("ob"), &[])
}

fn workspaces(world: &World) -> Res<Vec<String>> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    let mut names: Vec<String> = state
        .get("workspaces")
        .and_then(Value::as_object)
        .map_or_default(|listed| listed.keys().cloned().collect());
    names.sort();

    Ok(names)
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn registered(world: &World) -> Res<String> {
    let listed = Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .args(["worktree", "list", "--porcelain"])
        .output()?;

    Ok(String::from_utf8(listed.stdout)?)
}

/// A process that runs as workspace `ws` of `world`, as the agent's apps do.
fn running_as(world: &World, ws: &str) -> Res<Child> {
    Ok(Command::new("sleep")
        .arg("300")
        .env("OVERBRIDGE_ROOT", &world.root)
        .env("OVERBRIDGE_NAME", ws)
        .stdin(Stdio::null())
        .spawn()?)
}

#[test]
fn a_removed_workspace_loses_its_tab_worktree_and_state_and_what_ran_in_it() -> Res<()> {
    let server = Server::start("rm-all");
    session(&server, &["w1", "w2"])?;
    let world = world("rm")?;
    let mut app = running_as(&world, "w1")?;
    let mut other = running_as(&world, "w2")?;

    let got = run(&server, &world, &["rm", "w1"])?;

    assert_eq!(
        (got.code, got.err.contains("removed w1")),
        (0, true),
        "{}",
        got.err
    );
    assert_eq!(got.out, "", "rm prints nothing on stdout");
    assert!(got.err.contains("stopped 1 process of w1 ("), "{}", got.err);
    assert_eq!(app.wait()?.signal(), Some(15));
    assert_eq!(workspaces(&world)?, ["w2", "w6"]);
    assert_eq!(windows(&server), ["@root", "w2"]);
    assert!(!world.root.join("w1").exists(), "the folder is gone");
    assert!(
        !registered(&world)?.contains("/w1/app"),
        "git no longer lists the worktree"
    );
    assert!(
        other.try_wait()?.is_none(),
        "another workspace's process keeps running"
    );
    other.kill()?;
    other.wait()?;

    Ok(())
}

#[test]
fn uncommitted_work_stops_the_removal_until_it_is_forced() -> Res<()> {
    let server = Server::start("rm-dirty");
    session(&server, &["w1"])?;
    let world = world("rmdirty")?;

    let refused = run(&server, &world, &["rm", "w1"])?;

    assert_eq!(refused.code, 1);
    assert_eq!(
        refused.err,
        "overbridge: w1 has uncommitted changes in: app (use --force to discard)"
    );
    assert_eq!(windows(&server), ["@root", "w1"]);
    assert!(
        world.root.join("w1/app/dirty.txt").exists(),
        "the refused removal kept the file"
    );

    let forced = run(&server, &world, &["rm", "-f", "w1"])?;

    assert_eq!(forced.code, 0, "{}", forced.err);
    assert!(
        !world.root.join("w1").exists(),
        "the forced removal deleted the folder"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_worktree_git_will_not_remove_leaves_the_rest_gone_and_says_so() -> Res<()> {
    let server = Server::start("rm-partial");
    session(&server, &["w5"])?;
    let world = world("rmpartial")?;

    let got = run(&server, &world, &["rm", "w5"])?;

    assert_eq!(got.code, 1);
    assert!(
        got.err.starts_with("overbridge: w5 is partly removed (the app worktrees are gone, its tab, agent and processes stopped); removing the lib worktree failed:"),
        "{}",
        got.err
    );
    assert!(
        !world.root.join("w5/app").exists(),
        "the first worktree went"
    );
    assert!(world.root.join("w5/lib").exists(), "the locked one stayed");
    assert!(
        workspaces(&world)?.contains(&"w5".to_owned()),
        "state still lists it"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn the_library_entry_words_a_refusal_as_an_error_and_removes_an_orphan() -> Res<()> {
    let server = Server::start("rm-lib");
    session(&server, &[])?;
    let dirty = world("rmdirty")?;
    let orphan = world("rmorphan")?;
    let env = |world: &World| ob_cli::Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: None,
    };
    let client = server.client("ob");
    let var = |_name: &str| None;
    let mut err = Vec::new();
    let mut io = RemoveIo {
        err: &mut err,
        mux: &client,
        var: &var,
    };

    assert_eq!(
        remove_workspace(&env(&dirty), "w1", false, &mut io),
        Err(RemoveError::Failed(
            "w1 has uncommitted changes in: app (use --force to discard)".to_owned()
        ))
    );
    assert_eq!(
        remove_workspace(&env(&orphan), "w9", false, &mut io),
        Ok(())
    );
    assert!(
        !orphan.root.join("w9").exists(),
        "the orphan folder is gone"
    );
    assert!(
        String::from_utf8(err)?.contains("removed orphan w9 (worktrees: app)"),
        "the log names it"
    );

    Ok(())
}
