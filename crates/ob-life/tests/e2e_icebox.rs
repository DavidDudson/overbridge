//! `icebox`, `relaunch` and `model` against a real tmux server and a fixture root: the workspace is marked, its handoff written and its tab closed.

mod common;
mod exe;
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
    run_as(server, world, words, &[])
}

fn run_as(server: &Server, world: &World, words: &[&str], vars: &[(&str, &str)]) -> Res<Ran> {
    drive(world, None, &args(words), &server.client("ob"), vars)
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

/// A stand-in for `ob` that stays up, for the reopened tab's panes: one that exits takes its window before it is split.
fn stub_own_command(world: &World) -> Res<String> {
    let script = world.root.join("ob");

    exe::write(&script, "#!/bin/sh\nexec cat\n")?;

    Ok(script.to_string_lossy().into_owned())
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
    assert_eq!(ran.out, format!("iceboxed w1. The handoff is at {handoff}"));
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
        text.contains("`overbridge thaw w1` was run. Check each PR and branch, then continue")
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
            "overbridge: w1 has uncommitted changes or unpushed commits in app. Commit and push first"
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
            "overbridge: usage: overbridge icebox <name> [--wait-inbox] [--prune] [--drop-worktree]"
        )
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);

    Ok(())
}

#[test]
fn the_tab_the_command_runs_in_hands_over_to_the_one_that_waits_before_it_closes() -> Res<()> {
    let server = Server::start("icebox-own");
    session(&server)?;

    for name in ["w2", "w1"] {
        assert!(
            server
                .tmux(&["new-window", "-t", "ob", "-n", name, "cat"])
                .ok
        );
    }
    let world = world("go")?;
    pushed(&world)?;
    std::fs::create_dir_all(world.root.join(".overbridge/agent"))?;
    std::fs::write(
        world.root.join(".overbridge/agent/w2.json"),
        "{\"state\":\"waiting\",\"at\":4102444800000}\n",
    )?;

    let ran = run(&server, &world, &["icebox", "w1"])?;
    let active = server
        .tmux(&["display-message", "-p", "-t", "=ob:", "#{window_name}"])
        .stdout;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(windows(&server), ["@root", "w2"]);
    assert_eq!(active.trim(), "w2");

    Ok(())
}

#[test]
fn a_model_switch_stores_the_launch_and_writes_a_relaunch_handoff() -> Res<()> {
    let server = Server::start("model");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;
    let own = stub_own_command(&world)?;

    let ran = run_as(
        &server,
        &world,
        &["model", "w1", "opus"],
        &[
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
            ("OVERBRIDGE_SELF", own.as_str()),
        ],
    )?;
    let after = state(&world)?;
    let launch = &after["workspaces"]["w1"]["launch"];
    let out = ran.out.clone();
    let handoff = out
        .strip_prefix("relaunching w1 on opus. The handoff is at ")
        .unwrap_or_default();

    assert_eq!(ran.code, 0, "{}", ran.err);

    let text = std::fs::read_to_string(handoff)?;

    assert_eq!(launch["args"], serde_json::json!(["--model", "opus"]));
    assert!(handoff.ends_with("-relaunch.md"), "{handoff}");
    assert!(
        text.contains("`overbridge model w1 opus` restarted the agent on opus"),
        "{text}"
    );

    Ok(())
}

#[test]
fn a_change_for_the_next_turn_is_stored_and_cleared_one_setting_at_a_time() -> Res<()> {
    let server = Server::start("when-idle");
    session(&server)?;
    let world = world("go")?;

    let set = run(
        &server,
        &world,
        &["model", "w1", "opus", "--effort", "low", "--when-idle"],
    )?;
    let after_set = state(&world)?["workspaces"]["w1"]["launch"]["args"].clone();
    let cleared = run(
        &server,
        &world,
        &["model", "w1", "--effort", "default", "--when-idle"],
    )?;
    let after_clear = state(&world)?["workspaces"]["w1"]["launch"]["args"].clone();

    assert_eq!(
        set.out.trim(),
        "w1 set to opus --effort low. It applies at the agent's next start",
        "{}",
        set.err
    );
    assert_eq!(
        after_set,
        serde_json::json!(["--model", "opus", "--effort", "low"])
    );
    assert_eq!(cleared.code, 0, "{}", cleared.err);
    assert_eq!(after_clear, serde_json::json!(["--model", "opus"]));

    Ok(())
}

#[test]
fn a_relaunch_that_must_not_happen_is_refused_before_anything_is_written() -> Res<()> {
    let server = Server::start("relaunch");
    session(&server)?;
    let world = world("go")?;
    let before = state(&world)?;

    let iceboxed = run(&server, &world, &["relaunch", "w4"])?;
    let usage = run(&server, &world, &["relaunch"])?;
    let env = run(&server, &world, &["relaunch", "w1", "--env", "A=1"])?;
    let bad = run(&server, &world, &["model", "w1", "-x"])?;

    assert_eq!(iceboxed.code, 1);
    assert!(
        iceboxed
            .err
            .contains("w4 is iceboxed. `overbridge thaw w4` starts its agent"),
        "{}",
        iceboxed.err
    );
    assert_eq!(usage.code, 1);
    assert!(
        usage.err.contains("usage: overbridge relaunch <name>"),
        "{}",
        usage.err
    );
    assert_eq!(env.code, 1);
    assert!(
        env.err
            .contains("--env and agent arguments are for the user"),
        "{}",
        env.err
    );
    assert_eq!(bad.code, 1);
    assert!(
        bad.err
            .contains("Unknown option '-x'. To specify a positional"),
        "{}",
        bad.err
    );
    assert_eq!(state(&world)?, before);

    Ok(())
}

#[test]
fn waiting_for_the_inbox_is_its_own_reason_and_keeps_unsaved_work() -> Res<()> {
    let server = Server::start("icebox-wait-inbox");
    session(&server)?;
    let world = world("go")?;

    let ran = run(&server, &world, &["icebox", "w1", "--wait-inbox"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(
        state(&world)?
            .pointer("/workspaces/w1/iceboxed/reason")
            .and_then(Value::as_str),
        Some("inbox-wait")
    );

    Ok(())
}

#[test]
fn the_next_major_release_takes_pause_and_refuses_the_old_flag() -> Res<()> {
    let server = Server::start("pause-next");
    session(&server)?;
    let world = world("go")?;
    let next = [("OVERBRIDGE_NEXT", "1")];

    let old = run_as(&server, &world, &["icebox", "w1", "--wait-inbox"], &next)?;

    assert_eq!(old.code, 1);
    assert!(
        old.err.contains("is now `overbridge pause <name>`"),
        "{}",
        old.err
    );

    let paused = run_as(&server, &world, &["pause", "w1"], &next)?;

    assert_eq!(paused.code, 0, "{}", paused.err);
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["iceboxed"]["reason"],
        "inbox-wait"
    );

    Ok(())
}
