//! `rm <ws> --begin` through the command line against a real tmux server and real git worktrees: it marks the workspace and starts the
//! worker, refuses unsaved work unless it is a kill, and leaves every tab where it is for the calling frontend to move.

mod common;
mod tmux;

use common::{Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

fn session(server: &Server, tabs: &[&str]) -> Res<()> {
    let made = server.tmux(&["new-session", "-d", "-s", "ob", "-n", "@root", "-x", "200", "-y", "50", "cat"]);

    assert!(made.ok, "{}", made.stderr);

    for tab in tabs {
        let opened = server.tmux(&["new-window", "-d", "-t", "ob", "-n", tab, "cat"]);

        assert!(opened.ok, "{}", opened.stderr);
    }

    Ok(())
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

fn mark(world: &World) -> Res<Value> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(world.root.join(".overbridge/state.json"))?)?;

    Ok(state["workspaces"]["w1"]["removing"].clone())
}

/// A worker that only records how it was started, so the test never runs the real removal.
fn fake_worker(world: &World) -> Res<String> {
    let script = world.root.join("fake-ob.sh");

    std::fs::write(&script, "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n")?;
    std::fs::set_permissions(&script, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;

    Ok(script.display().to_string())
}

fn begin(server: &Server, world: &World, own: &str, words: &[&str]) -> Res<(i32, String)> {
    let got = drive(world, None, &args(words), &server.client("ob"), &[("OVERBRIDGE_SELF", own)])?;

    Ok((got.code, format!("{}{}", got.out, got.err)))
}

#[test]
fn a_kill_begin_marks_and_starts_the_worker_and_leaves_every_tab_open() -> Res<()> {
    let server = Server::start("rmb-kill");
    session(&server, &["w1", "w2"])?;
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;

    let (code, err) = begin(&server, &world, &own, &["rm", "w1", "--begin", "--cause", "kill"])?;
    let marked = mark(&world)?;

    assert_eq!((code, err.as_str(), marked["cause"].clone()), (0, "", Value::from("kill")));
    assert_eq!(marked["pid"].as_u64().is_some(), true, "the worker's pid is recorded");
    assert_eq!(windows(&server), ["@root", "w1", "w2"], "the frontend moves the user, not the command");

    Ok(())
}

#[test]
fn a_begin_without_kill_refuses_unsaved_work_and_a_bad_cause_is_a_usage_error() -> Res<()> {
    let server = Server::start("rmb-refuse");
    session(&server, &["w1"])?;
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;

    assert_eq!(
        begin(&server, &world, &own, &["rm", "w1", "--begin"])?,
        (1, "overbridge: w1 has uncommitted changes or unpushed commits; not removing".to_owned())
    );
    assert_eq!(mark(&world)?, Value::Null);
    assert_eq!(
        begin(&server, &world, &own, &["rm", "w1", "--begin", "--cause", "merged"])?,
        (1, "overbridge: usage: overbridge rm <name> --begin [--cause cleanup|kill|watching]".to_owned())
    );

    Ok(())
}
