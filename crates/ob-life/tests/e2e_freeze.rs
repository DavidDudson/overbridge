//! `icebox --prune` and `--drop-worktree` and the apps an icebox stops, over real git worktrees and real processes.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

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

/// The worktrees git lists for the bare clone of `app`.
fn worktrees(world: &World) -> Res<String> {
    let listed = std::process::Command::new("git")
        .arg("-C")
        .arg(world.root.join(".bare/app.git"))
        .args(["worktree", "list", "--porcelain"])
        .output()?;

    Ok(String::from_utf8_lossy(&listed.stdout).into_owned())
}

/// Whether `pid` still runs; a zombie nobody reaped yet is gone for this purpose.
fn process_alive(pid: u64) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let state = stat
        .rsplit_once(") ")
        .map(|(_name, rest)| rest.chars().next());

    state != Some(Some('Z'))
}

#[test]
fn pruning_deletes_only_what_git_ignores_and_keeps_the_rest_with_its_reason() -> Res<()> {
    let obd = server()?;
    let world = world("frzprune")?;
    let app = world.root.join("w1/app");

    let ran = run(&obd, &world, &["icebox", "w1", "--prune"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.starts_with("iceboxed w1. The handoff is at "),
        "{}",
        ran.out
    );
    assert_eq!(
        ran.err,
        "kept app/tracked.txt: not ignored by git\nkept app/kept.md: not ignored by git\nkept app/ex/out.txt: outside the repo\npruned app/node_modules"
    );
    assert!(!app.join("node_modules").exists());
    assert!(app.join("tracked.txt").exists() && app.join("kept.md").exists());
    assert!(std::path::Path::new(&format!("{}.out/out.txt", world.root.display())).exists());
    assert_eq!(obd.typed(), reaped());

    Ok(())
}

#[test]
fn dropping_removes_the_worktree_and_records_the_branch_for_thaw() -> Res<()> {
    let obd = server()?;
    let world = world("frzprune")?;

    let ran = run(
        &obd,
        &world,
        &["icebox", "w1", "--prune", "--drop-worktree"],
    )?;
    let after = state(&world)?;
    let handoff = std::fs::read_to_string(
        after["workspaces"]["w1"]["iceboxed"]["handoff"]
            .as_str()
            .unwrap_or_default(),
    )?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(!world.root.join("w1/app").exists());
    assert!(!worktrees(&world)?.contains("/w1/app"));
    assert_eq!(
        after["workspaces"]["w1"]["iceboxed"]["dropped"],
        json!([{"repo": "app", "branch": "feat/x"}])
    );
    assert_eq!(
        after["workspaces"]["w1"]["repos"]["app"]["branch"],
        "feat/x"
    );
    assert!(
        handoff.contains("was run and recreated the worktrees."),
        "{handoff}"
    );
    assert_eq!(obd.typed(), reaped());

    Ok(())
}

#[test]
fn a_thaw_whose_scaffold_failed_keeps_the_dropped_worktrees_for_the_next() -> Res<()> {
    let obd = server()?;
    let world = world("frzprune")?;
    run(
        &obd,
        &world,
        &["icebox", "w1", "--prune", "--drop-worktree"],
    )?;
    // a folder where the workspace's memory file goes
    let memory = world.root.join("w1/CLAUDE.md");
    drop(std::fs::remove_file(&memory));
    std::fs::create_dir_all(&memory)?;

    let failed = run(&obd, &world, &["thaw", "w1"])?;

    assert_eq!(failed.code, 1, "{}", failed.out);
    assert!(!world.root.join("w1/app").exists());
    assert_eq!(
        state(&world)?["workspaces"]["w1"]["iceboxed"]["dropped"],
        json!([{"repo": "app", "branch": "feat/x"}])
    );

    std::fs::remove_dir(&memory)?;
    let thawed = run(&obd, &world, &["thaw", "w1"])?;

    assert_eq!(thawed.code, 0, "{}", thawed.err);
    assert!(world.root.join("w1/app").exists());

    Ok(())
}

#[test]
fn a_drop_that_would_lose_ignored_files_is_refused_before_anything_changes() -> Res<()> {
    let obd = server()?;
    let world = world("frzprune")?;
    let before = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;

    let ran = run(&obd, &world, &["icebox", "w1", "--drop-worktree"])?;

    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            1,
            "overbridge: w1: --drop-worktree would delete ignored files git does not track: app/node_modules/. Move them out, or list them in icebox.prune and pass --prune"
        )
    );
    assert_eq!(
        std::fs::read_to_string(world.root.join(".overbridge/state.json"))?,
        before
    );
    assert!(world.root.join("w1/app/node_modules/pkg/a.js").exists());
    assert_eq!(obd.typed(), []);

    Ok(())
}

#[test]
fn a_drop_git_refuses_leaves_the_workspace_iceboxed_and_still_ends_its_agent() -> Res<()> {
    let obd = server()?;
    let world = world("frzlocked")?;

    let ran = run(&obd, &world, &["icebox", "w1", "--drop-worktree"])?;

    assert_eq!(ran.code, 1);
    assert!(
        ran.err.starts_with(
            "overbridge: w1 is iceboxed but not fully reclaimed: cannot drop w1/app: "
        ),
        "{}",
        ran.err
    );
    assert!(state(&world)?["workspaces"]["w1"]["iceboxed"].is_object());
    assert!(world.root.join("w1/app").exists());
    assert_eq!(obd.typed(), reaped());

    Ok(())
}

#[test]
fn an_icebox_stops_every_running_app_whatever_its_when_and_closes_the_browser_panel() -> Res<()> {
    let obd = server()?;
    let world = world("frzapp")?;
    let records = world.root.join("w1/.overbridge/apps/app");
    let mut pids = Vec::new();

    for id in ["web", "job", "@browser"] {
        let record: Value = serde_json::from_str(&std::fs::read_to_string(
            records.join(format!("{id}.json")),
        )?)?;

        pids.push(record["pid"].as_u64().ok_or("pid")?);
    }
    assert!(process_alive(pids[0]));

    let ran = run(&obd, &world, &["icebox", "w1"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);

    for pid in pids {
        assert!(!process_alive(pid), "pid {pid} still runs");
    }
    assert_eq!(std::fs::read_dir(&records)?.count(), 0);
    assert_eq!(
        std::fs::read_to_string(world.root.join("stop.log"))?,
        "stop 4100\nstop job\n"
    );

    Ok(())
}
