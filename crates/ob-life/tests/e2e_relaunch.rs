//! `relaunch` and `model` against a fixture root and a stand-in server: the agent starts again on the handoff with
//! `state.json`'s stored launch settings.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod exe;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const STARTED: &str = "w1: its agent runs on the server";

fn server() -> Res<FakeObd> {
    Ok(FakeObd::serving(&["/agent/ensure/w1"])?)
}

fn ensure(body: &str) -> (String, String) {
    ("/agent/ensure/w1".to_owned(), body.to_owned())
}

fn run(obd: &FakeObd, world: &World, words: &[&str]) -> Res<Ran> {
    run_as(obd, world, words, &[])
}

/// `run` with more environment, such as an agent's identity.
fn run_as(obd: &FakeObd, world: &World, words: &[&str], more: &[(&str, &str)]) -> Res<Ran> {
    let home = world.root.join("home").to_string_lossy().into_owned();
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

    let mut vars = vec![
        ("HOME", home.as_str()),
        ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
    ];
    vars.extend_from_slice(more);

    drive_with(
        world,
        None,
        &words,
        Opts {
            extra: &vars,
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

/// The path a `relaunching <ws>.... The handoff is at <path>` line names.
fn handoff_of(out: &str) -> &str {
    out.trim()
        .rsplit_once("handoff is at ")
        .map_or("", |(_, path)| path)
}

#[test]
fn a_relaunch_stores_the_shorthands_and_restarts_the_agent_on_the_handoff() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;

    let ran = run(
        &obd,
        &world,
        &[
            "relaunch",
            "w1",
            "--no-code-mode",
            "--chrome",
            "--prompt",
            "go on",
        ],
    )?;

    assert_eq!((ran.code, ran.err.as_str()), (0, STARTED));
    assert!(
        ran.out.starts_with("relaunching w1. The handoff is at "),
        "{}",
        ran.out
    );
    assert!(
        std::path::Path::new(handoff_of(&ran.out)).is_file(),
        "{}",
        ran.out
    );
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["launch"],
        json!({"env": {"CLAUDE_CODE_EXPERIMENTAL_CODE_MODE": "0"}, "args": ["--chrome"]})
    );
    assert_eq!(
        obd.typed(),
        [ensure(
            r#"{"prompt":"/read-handoff --then go on","resume":true}"#
        )]
    );

    let fresh = run(&obd, &world, &["relaunch", "w1", "--fresh"])?;

    assert_eq!(fresh.code, 0, "{}", fresh.err);
    assert_eq!(state(&world)?["workspaces"]["w1"].get("launch"), None);
    assert_eq!(
        obd.typed().last(),
        Some(&ensure(r#"{"prompt":"/read-handoff","resume":false}"#))
    );

    Ok(())
}

#[test]
fn a_user_only_setting_or_a_bad_pair_is_refused_before_anything_is_written() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;

    let bad = run(&obd, &world, &["relaunch", "w1", "--env", "BAD"])?;
    let reserved = run(&obd, &world, &["relaunch", "w1", "--env", "OVERBRIDGE_X=1"])?;
    let from_agent = run_as(
        &obd,
        &world,
        &["relaunch", "w1", "--env", "A=1", "--", "--q"],
        &[("CLAUDECODE", "1")],
    )?;

    assert_eq!(
        (bad.code, bad.err.as_str()),
        (1, "overbridge: --env 'BAD': expected NAME=VALUE")
    );
    assert_eq!(
        (reserved.code, reserved.err.as_str()),
        (
            1,
            "overbridge: --env 'OVERBRIDGE_X=1': OVERBRIDGE_* variables are set by overbridge"
        )
    );
    assert_eq!(from_agent.code, 1);
    assert!(
        from_agent
            .err
            .starts_with("overbridge: --env and agent arguments are for the user"),
        "{}",
        from_agent.err
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);
    assert_eq!(obd.typed(), []);

    Ok(())
}

#[test]
fn the_orchestrators_effort_is_stored_for_the_user_and_refused_to_an_agent() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;

    let refused = run_as(
        &obd,
        &world,
        &["model", "@root", "--effort", "low"],
        &[("CLAUDECODE", "1")],
    )?;
    let set = run(&obd, &world, &["model", "@root", "--effort", "low"])?;

    assert_eq!(
        (refused.code, refused.err.as_str()),
        (
            1,
            "overbridge: only the user can change the orchestrator's model or effort"
        )
    );
    assert_eq!(
        (set.code, set.out.as_str()),
        (0, "@root set. It applies at the orchestrator's next start")
    );
    assert_eq!(
        state(&world)?["orchestrator"]["launch"],
        json!({"env": {}, "args": ["--effort", "low"]})
    );

    Ok(())
}

#[test]
fn a_running_orchestrator_is_asked_to_restart_but_not_for_a_model_claude_rejects() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    let agents = world.root.join(".overbridge/agent");
    std::fs::create_dir_all(&agents)?;
    let own = std::process::id();
    std::fs::write(
        agents.join("@root.launcher.json"),
        json!({"pid": own, "child": own}).to_string(),
    )?;
    let bin = world.root.join("bin");
    std::fs::create_dir_all(&bin)?;
    exe::write(
        &bin.join("claude"),
        "#!/bin/sh\necho '[claude-code:unrecognized_model]'; exit 1\n",
    )?;
    let path = format!("{}:{}", bin.display(), std::env::var("PATH")?);
    let asked = agents.join("@root.relaunch.json");

    let rejected = run_as(
        &obd,
        &world,
        &["model", "@root", "nope"],
        &[("PATH", &path)],
    )?;
    let untouched = !asked.exists();
    let set = run(&obd, &world, &["model", "@root", "--effort", "low"])?;

    assert_eq!(
        (rejected.code, rejected.err.as_str(), untouched),
        (
            1,
            "overbridge: model 'nope' is not recognized by the installed claude",
            true
        )
    );
    assert_eq!(set.out, "@root set. It restarts when the current turn ends");
    let request: Value = serde_json::from_str(&std::fs::read_to_string(&asked)?)?;
    assert_eq!(
        (&request["session"], &request["whenIdle"]),
        (&json!("continue"), &json!(true))
    );

    Ok(())
}

#[test]
fn keep_launch_restarts_on_the_stored_settings() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;
    let first = run(&obd, &world, &["relaunch", "w1", "--chrome"])?;
    assert_eq!((first.code, first.err.as_str()), (0, STARTED));

    let kept = run(&obd, &world, &["relaunch", "w1", "--keep-launch"])?;

    assert_eq!((kept.code, kept.err.as_str()), (0, STARTED));
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["launch"]["args"],
        json!(["--chrome"])
    );
    let mixed = run(
        &obd,
        &world,
        &["relaunch", "w1", "--keep-launch", "--no-code-mode"],
    )?;
    assert_eq!(
        (mixed.code, mixed.err.as_str()),
        (1, "overbridge: --keep-launch takes no launch settings")
    );

    Ok(())
}

#[test]
fn a_model_switch_sticks_in_the_record_prints_back_and_default_drops_it() -> Res<()> {
    let obd = server()?;
    let world = world("go")?;

    let switched = run(&obd, &world, &["model", "w1", "opus"])?;

    assert_eq!((switched.code, switched.err.as_str()), (0, STARTED));
    assert!(
        switched
            .out
            .starts_with("relaunching w1 on opus. The handoff is at "),
        "{}",
        switched.out
    );
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["launch"],
        json!({"env": {}, "args": ["--model", "opus"]})
    );

    let shown = run(&obd, &world, &["model", "w1"])?;

    assert_eq!((shown.code, shown.out.as_str()), (0, "opus"));

    let dropped = run(&obd, &world, &["model", "w1", "default"])?;
    let shown_again = run(&obd, &world, &["model", "w1"])?;

    assert_eq!(dropped.code, 0, "{}", dropped.err);
    assert_eq!(state(&world)?["workspaces"]["w1"].get("launch"), None);
    assert_eq!(shown_again.out, "default");

    Ok(())
}
