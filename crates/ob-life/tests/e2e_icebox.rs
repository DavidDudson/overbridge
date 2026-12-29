//! `icebox`, `relaunch` and `model` against a fixture root and a stand-in server: the workspace is marked, its handoff written and its agent ended.

mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use serde_json::Value;

fn server() -> Res<FakeObd> {
    Ok(FakeObd::serving(&[
        "/agent/ensure/w1",
        "/session/workspace/w1/reap",
    ])?)
}

fn run(obd: &FakeObd, world: &World, words: &[&str]) -> Res<Ran> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

    drive_with(
        world,
        None,
        &words,
        Opts {
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

/// What a server is asked when `w1`'s agent is ended.
fn reaped() -> [(String, String); 1] {
    [("/session/workspace/w1/reap".to_owned(), String::new())]
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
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
fn an_iceboxed_workspace_is_marked_with_its_handoff_and_its_agent_ends() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    pushed(&world)?;

    let ran = run(&obd, &world, &["icebox", "w1"])?;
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
    assert_eq!(obd.typed(), reaped());

    Ok(())
}

#[test]
fn what_cannot_be_iceboxed_is_refused_and_left_as_it_was() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;

    let unsaved = run(&obd, &world, &["icebox", "w1"])?;
    let again = run(&obd, &world, &["icebox", "w4"])?;
    let ghost = run(&obd, &world, &["icebox", "ghost"])?;
    let usage = run(&obd, &world, &["icebox"])?;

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
    assert_eq!(obd.typed(), []);

    Ok(())
}

#[test]
fn a_model_switch_stores_the_launch_and_writes_a_relaunch_handoff() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    pushed(&world)?;

    let ran = run(&obd, &world, &["model", "w1", "opus"])?;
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
    let obd = server()?;
    let world = world("go")?;

    let set = run(
        &obd,
        &world,
        &["model", "w1", "opus", "--effort", "low", "--when-idle"],
    )?;
    let after_set = state(&world)?["workspaces"]["w1"]["launch"]["args"].clone();
    let cleared = run(
        &obd,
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
    let obd = server()?;
    let world = world("go")?;
    let before = state(&world)?;

    let iceboxed = run(&obd, &world, &["relaunch", "w4"])?;
    let usage = run(&obd, &world, &["relaunch"])?;
    let env = run(&obd, &world, &["relaunch", "w1", "--env", "A=1"])?;
    let bad = run(&obd, &world, &["model", "w1", "-x"])?;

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
    let world = world("go")?;
    let words = ["icebox", "w1", "--wait-inbox"].map(str::to_owned);

    let ran = drive(&world, None, &words, &[])?;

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
    let world = world("go")?;
    let next = [("OVERBRIDGE_NEXT", "1")];

    let old = drive(
        &world,
        None,
        &["icebox", "w1", "--wait-inbox"].map(str::to_owned),
        &next,
    )?;

    assert_eq!(old.code, 1);
    assert!(
        old.err.contains("is now `overbridge pause <name>`"),
        "{}",
        old.err
    );

    let paused = drive(&world, None, &["pause", "w1"].map(str::to_owned), &next)?;

    assert_eq!(paused.code, 0, "{}", paused.err);
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["iceboxed"]["reason"],
        "inbox-wait"
    );

    Ok(())
}
