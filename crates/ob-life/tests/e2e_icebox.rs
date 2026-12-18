//! `icebox` against a real tmux server and a fixture root: the workspace is marked, its handoff written and its tab closed.

mod common;
mod tmux;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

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

fn run(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    drive(world, None, &args(words), &server.client("ob"), &[])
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

/// Give w1's worktree a remote-tracking ref, so its one commit counts as pushed.
fn pushed(world: &World) -> Res<()> {
    let made = std::process::Command::new("git")
        .args(["-C"])
        .arg(world.root.join("w1/app"))
        .args(["update-ref", "refs/remotes/origin/feat/x", "HEAD"])
        .output()?;

    if made.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&made.stderr).into_owned().into())
    }
}

#[test]
fn an_iceboxed_workspace_is_marked_with_its_handoff_and_its_tab_closes() -> Res<()> {
    let server = Server::start("icebox");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w1", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;

    let ran = run(&server, &world, &["icebox", "w1"])?;
    let after = state(&world)?;
    let mark = &after["workspaces"]["w1"]["iceboxed"];
    let handoff = mark["handoff"].as_str().unwrap_or_default().to_owned();
    let text = std::fs::read_to_string(&handoff)?;

    assert_eq!(ran.code, 0);
    assert_eq!(ran.out, format!("iceboxed w1; handoff at {handoff}"));
    assert!(
        handoff.starts_with(&format!(
            "{}/w1/.overbridge/handoffs/",
            world.root.display()
        )) && handoff.ends_with("-icebox.md"),
        "{handoff}"
    );
    assert_eq!(mark["reason"], "frozen");
    assert!(
        mark["since"]
            .as_str()
            .is_some_and(|since| since.ends_with('Z'))
    );
    assert!(
        text.contains("`overbridge thaw w1` was run; check each PR and branch, then carry on")
            && text.contains("feat/x"),
        "{text}"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn what_cannot_be_iceboxed_is_refused_and_left_as_it_was() -> Res<()> {
    let server = Server::start("icebox-refused");
    session(&server)?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;

    let unsaved = run(&server, &world, &["icebox", "w1"])?;
    let again = run(&server, &world, &["icebox", "w4"])?;
    let ghost = run(&server, &world, &["icebox", "ghost"])?;
    let usage = run(&server, &world, &["icebox"])?;

    assert_eq!(
        (unsaved.code, unsaved.err.as_str()),
        (
            1,
            "overbridge: w1 has uncommitted changes or unpushed commits in app; commit and push first"
        )
    );
    assert_eq!(
        (again.code, again.err.as_str()),
        (1, "overbridge: w4 is already iceboxed")
    );
    assert_eq!(
        (ghost.code, ghost.err.as_str()),
        (1, "overbridge: no workspace 'ghost'")
    );
    assert_eq!(
        (usage.code, usage.err.as_str()),
        (
            1,
            "overbridge: usage: overbridge icebox <name> [--prune] [--drop-worktree]"
        )
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);

    Ok(())
}

#[test]
fn a_flag_or_the_callers_own_tab_is_left_to_typescript() -> Res<()> {
    let server = Server::start("icebox-ts");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-t", "ob", "-n", "w1", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;

    let pruned = run(&server, &world, &["icebox", "w1", "--prune"])?;
    let dropped = run(&server, &world, &["icebox", "w1", "--drop-worktree"])?;
    let own = run(&server, &world, &["icebox", "w1"])?;

    assert_eq!((pruned.code, dropped.code, own.code), (-1, -1, -1));
    assert_eq!(std::fs::read_to_string(&file)?, before);
    assert_eq!(windows(&server), ["@root", "w1"]);

    Ok(())
}
