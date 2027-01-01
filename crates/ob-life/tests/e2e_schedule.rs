//! `schedule tick` over a fixture root. The child `start` is a stand-in that logs its call and records the workspace.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod exe;
#[expect(dead_code, reason = "no test here reads what was typed")]
mod fake_obd;

use std::process::Command;
use std::sync::mpsc;
use std::time::Duration;

use common::{Opts, Res, World, drive_with, world};
use fake_obd::FakeObd;
use ob_automation::{AutomationSection, Log, Outcome, Query};
use pretty_assertions::assert_eq;
use serde_json::json;

const NIGHTLY: &str =
    "schedules:\n  jobs:\n    nightly: { cron: '0 3 * * *', repo: app, task: audit }\n";

fn fixture(config: &str, fake_start: &str) -> Res<World> {
    let world = world("")?;
    std::fs::write(
        world.root.join("repos.toml"),
        "[repos.app]\nurl = \"git@github.com:o/r.git\"\n",
    )?;
    std::fs::write(world.root.join("config.yml"), format!("{config}{NIGHTLY}"))?;
    write_start(&world, fake_start)?;

    Ok(world)
}

/// Replace the stand-in: it logs the repo, task name and prompt, then runs `then`.
fn write_start(world: &World, then: &str) -> std::io::Result<()> {
    let root = world.root.to_string_lossy();

    exe::write(
        &world.root.join("fake-ob"),
        format!("#!/bin/sh\necho \"$2 $4 $5\" >> '{root}/starts.log'\n{then}\n"),
    )
}

/// A start that records the workspace it was asked for.
fn opens(world_root: &str) -> String {
    format!(
        r#"jq --arg ws "$4" '.workspaces[$ws] = {{repos: {{app: {{}}}}}}' '{world_root}/.overbridge/state.json' > '{world_root}/state.tmp'
mv '{world_root}/state.tmp' '{world_root}/.overbridge/state.json'
echo "$4""#
    )
}

fn working(config: &str) -> Res<World> {
    let world = fixture(config, "")?;
    let root = world.root.to_string_lossy().into_owned();
    write_start(&world, &opens(&root))?;

    Ok(world)
}

/// Let a tick record the schedule, then mark it as last dealt with long ago, so a run is due.
fn long_ago(world: &World) -> Res<()> {
    tick(world)?;

    due_again(world)
}

/// Bring the schedule due again, keeping what is known of its last run.
fn due_again(world: &World) -> Res<()> {
    let file = world.root.join(".overbridge/schedules.json");
    let mut marks: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    *marks
        .pointer_mut("/nightly/handled_at_secs")
        .ok_or("no mark")? = json!(0);
    std::fs::write(file, marks.to_string())?;

    Ok(())
}

fn tick(world: &World) -> Res<()> {
    let server = FakeObd::serving(&[])?;
    let own = world.root.join("fake-ob").to_string_lossy().into_owned();
    let words = ["schedule".to_owned(), "tick".to_owned()];
    let opts = Opts {
        extra: &[("OVERBRIDGE_SELF", own.as_str())],
        obd: Some(&server.api),
        ..Opts::default()
    };
    let ran = drive_with(world, None, &words, opts)?;
    assert_eq!(ran.code, 0, "{}", ran.err);

    Ok(())
}

/// How many runs `start` was asked for, each checked for its repo and task.
fn starts(world: &World) -> usize {
    let log = std::fs::read_to_string(world.root.join("starts.log")).unwrap_or_default();
    for line in log.lines() {
        assert!(
            line.starts_with("app sched-nightly-") && line.ends_with(" --prompt=audit"),
            "{line}"
        );
    }

    log.lines().count()
}

/// What the log says the schedule did, oldest first.
fn logged(world: &World) -> Vec<(String, Outcome)> {
    let log = Log::new(
        &world.root.join(".overbridge"),
        AutomationSection::default(),
    );

    log.page(&Query::default())
        .entries
        .into_iter()
        .rev()
        .filter(|entry| entry.trigger == "schedule")
        .map(|entry| (entry.action, entry.outcome))
        .collect()
}

fn said(entries: &[(&str, Outcome)]) -> Vec<(String, Outcome)> {
    entries
        .iter()
        .map(|(action, outcome)| ((*action).to_owned(), *outcome))
        .collect()
}

#[test]
fn missed_times_run_once_and_never_beside_an_open_run() -> Res<()> {
    let world = working("")?;

    tick(&world)?;
    assert_eq!(starts(&world), 0, "a new schedule waits for its time");

    long_ago(&world)?;
    tick(&world)?;
    tick(&world)?;
    assert_eq!(starts(&world), 1);

    due_again(&world)?;
    tick(&world)?;

    assert_eq!(starts(&world), 1);
    assert_eq!(
        logged(&world),
        said(&[("start", Outcome::Done), ("skip", Outcome::Skipped)])
    );

    Ok(())
}

#[test]
fn a_run_past_max_workspaces_is_held_until_there_is_room() -> Res<()> {
    // the fixture's two workspace folders are new, so both count as starting
    let world = working("max-workspaces: 1\n")?;
    long_ago(&world)?;

    tick(&world)?;
    assert_eq!(starts(&world), 0);

    std::fs::write(
        world.root.join("config.yml"),
        format!("max-workspaces: 9\n{NIGHTLY}"),
    )?;
    tick(&world)?;

    assert_eq!(starts(&world), 1);
    assert_eq!(
        logged(&world),
        said(&[("hold", Outcome::NoOp), ("start", Outcome::Done)])
    );

    Ok(())
}

#[test]
fn a_failed_start_is_logged_and_waits_for_the_next_due_time() -> Res<()> {
    let world = fixture(
        "",
        "echo \"overbridge: no agent. Open it with: overbridge tab ws --prompt 'audit secretword'\" >&2; exit 1",
    )?;
    long_ago(&world)?;

    tick(&world)?;
    tick(&world)?;

    assert_eq!(starts(&world), 1);
    assert_eq!(logged(&world), said(&[("start", Outcome::Failed)]));
    let log = Log::new(
        &world.root.join(".overbridge"),
        AutomationSection::default(),
    );
    let kept = format!("{:?}", log.page(&Query::default()).entries);
    assert!(
        kept.contains("no agent") && !kept.contains("secretword"),
        "{kept}"
    );

    Ok(())
}

#[test]
fn a_start_past_its_limit_takes_its_children_with_it() -> Res<()> {
    let world = fixture("life:\n  start-many:\n    child-timeout: 1s\n", "")?;
    let held = world.root.join("held");
    assert!(Command::new("mkfifo").arg(&held).status()?.success());
    write_start(&world, &format!("sleep 60 > '{}' &\nwait", held.display()))?;
    long_ago(&world)?;
    let (closed, ended) = mpsc::channel();
    // reads to the end only once every process holding the pipe open has gone
    std::thread::spawn(move || closed.send(std::fs::read(held).is_ok()));

    tick(&world)?;

    assert_eq!(logged(&world), said(&[("start", Outcome::Failed)]));
    assert_eq!(
        ended.recv_timeout(Duration::from_secs(5)),
        Ok(true),
        "the grandchild outlived the start"
    );

    Ok(())
}
