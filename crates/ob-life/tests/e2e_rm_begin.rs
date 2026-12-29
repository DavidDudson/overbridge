//! CLI `rm <ws> --begin` on real worktrees: marks the workspace, starts the worker and refuses unsaved work unless a kill.

mod common;
mod exe;

use common::{Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::Value;

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

fn mark(world: &World) -> Res<Value> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    Ok(state
        .pointer("/workspaces/w1/removing")
        .cloned()
        .unwrap_or_default())
}

/// A worker that only records how it was started, so the test never runs the real removal.
fn fake_worker(world: &World) -> Res<String> {
    let script = world.root.join("fake-ob.sh");

    exe::write(&script, "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n")?;

    Ok(script.display().to_string())
}

/// A worker that stays up, so the mark's pid keeps counting as a removal under way.
fn fake_pid_worker(world: &World) -> Res<String> {
    let script = world.root.join("fake-ob-alive.sh");

    exe::write(&script, "#!/bin/sh\nexec sleep 20\n")?;

    Ok(script.display().to_string())
}

fn begin(world: &World, own: &str, words: &[&str]) -> Res<(i32, String)> {
    let got = drive(world, None, &args(words), &[("OVERBRIDGE_SELF", own)])?;

    Ok((got.code, format!("{}{}", got.out, got.err)))
}

#[test]
fn a_kill_begin_marks_and_starts_the_worker() -> Res<()> {
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;

    let (code, err) = begin(&world, &own, &["rm", "w1", "--begin", "--cause", "kill"])?;
    let marked = mark(&world)?;

    assert_eq!(
        (code, err.as_str(), marked["cause"].clone()),
        (0, "", Value::from("kill"))
    );
    assert!(
        marked["pid"].as_u64().is_some(),
        "the worker's pid is recorded"
    );

    Ok(())
}

#[test]
fn a_begin_without_kill_refuses_unsaved_work_and_a_bad_cause_is_a_usage_error() -> Res<()> {
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;

    assert_eq!(
        begin(&world, &own, &["rm", "w1", "--begin"])?,
        (
            1,
            "overbridge: w1 has uncommitted changes or unpushed commits. Not removing".to_owned()
        )
    );
    assert_eq!(mark(&world)?, Value::Null);
    assert_eq!(
        begin(&world, &own, &["rm", "w1", "--begin", "--cause", "merged"])?,
        (
            1,
            "overbridge: usage: overbridge rm <name> --begin [--cause cleanup|kill|watching]"
                .to_owned()
        )
    );

    Ok(())
}

#[test]
fn a_second_begin_is_refused_and_keeps_the_first_workers_pid() -> Res<()> {
    let world = world("rmdirty")?;
    let own = fake_pid_worker(&world)?;
    let words = ["rm", "w1", "--begin", "--cause", "kill"];

    assert_eq!(begin(&world, &own, &words)?.0, 0);
    let first = mark(&world)?;

    assert_eq!(
        begin(&world, &own, &words)?,
        (1, "overbridge: w1 is already being removed".to_owned())
    );
    assert_eq!(mark(&world)?, first);

    Ok(())
}

#[test]
fn a_worker_that_cannot_start_leaves_the_workspace_unmarked() -> Res<()> {
    let world = world("rmdirty")?;

    let (code, said) = begin(
        &world,
        "/no/such/ob",
        &["rm", "w1", "--begin", "--cause", "kill"],
    )?;

    assert_eq!(code, 1);
    assert!(
        said.contains("could not start the removal worker"),
        "{said}"
    );
    assert_eq!(mark(&world)?, Value::Null);

    Ok(())
}

#[test]
fn an_orchestration_tab_and_a_flag_mix_are_refused() -> Res<()> {
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;

    let (root_code, root_said) = begin(&world, &own, &["rm", "@root", "--begin"])?;
    let (force_code, _said) = begin(&world, &own, &["rm", "w1", "--begin", "--force"])?;

    assert_eq!(
        (root_code, root_said.contains("orchestration tab")),
        (1, true)
    );
    assert_eq!((force_code, mark(&world)?), (1, Value::Null));

    Ok(())
}

#[test]
fn a_killed_review_environment_keeps_its_request_closed() -> Res<()> {
    let world = world("rmdirty")?;
    let own = fake_worker(&world)?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w1"]["review"] = serde_json::json!({ "slug": "Acme/App", "pr": 7 });
    std::fs::write(&file, state.to_string())?;

    let (code, err) = begin(&world, &own, &["rm", "w1", "--begin", "--cause", "kill"])?;
    let after: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;

    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(after["reviewDismissed"], serde_json::json!(["acme/app#7"]));

    Ok(())
}
