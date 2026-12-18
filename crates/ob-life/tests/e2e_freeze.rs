//! `icebox --prune` and `--drop-worktree` and the apps an icebox stops, over real git worktrees, real processes and a real tmux server.

mod common;
mod tmux;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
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

fn open_tab(server: &Server, name: &str) {
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", name, "cat"])
            .ok,
        "tmux could not open the tab {name}"
    );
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
fn process_alive(pid: u64) -> Res<bool> {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return Ok(false);
    };
    let state = stat
        .rsplit_once(") ")
        .map(|(_name, rest)| rest.chars().next());

    Ok(state != Some(Some('Z')))
}

#[test]
fn pruning_deletes_only_what_git_ignores_and_keeps_the_rest_with_its_reason() -> Res<()> {
    let server = Server::start("freeze-prune");
    session(&server)?;
    open_tab(&server, "w1");
    let world = world("frzprune")?;
    let app = world.root.join("w1/app");

    let ran = run(&server, &world, &["icebox", "w1", "--prune"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert!(
        ran.out.starts_with("iceboxed w1; handoff at "),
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
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn dropping_removes_the_worktree_and_records_the_branch_for_thaw() -> Res<()> {
    let server = Server::start("freeze-drop");
    session(&server)?;
    open_tab(&server, "w1");
    let world = world("frzprune")?;

    let ran = run(
        &server,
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
        handoff.contains("was run and recreated the worktrees;"),
        "{handoff}"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_drop_that_would_lose_ignored_files_is_refused_before_anything_changes() -> Res<()> {
    let server = Server::start("freeze-lose");
    session(&server)?;
    open_tab(&server, "w1");
    let world = world("frzprune")?;
    let before = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;

    let ran = run(&server, &world, &["icebox", "w1", "--drop-worktree"])?;

    assert_eq!(
        (ran.code, ran.err.as_str()),
        (
            1,
            "overbridge: w1: --drop-worktree would delete ignored files git does not track: app/node_modules/; move them out, or list them in icebox.prune and pass --prune"
        )
    );
    assert_eq!(
        std::fs::read_to_string(world.root.join(".overbridge/state.json"))?,
        before
    );
    assert!(world.root.join("w1/app/node_modules/pkg/a.js").exists());
    assert_eq!(windows(&server), ["@root", "w1"]);

    Ok(())
}

#[test]
fn a_drop_git_refuses_leaves_the_workspace_iceboxed_and_still_closes_its_tab() -> Res<()> {
    let server = Server::start("freeze-locked");
    session(&server)?;
    open_tab(&server, "w1");
    let world = world("frzlocked")?;

    let ran = run(&server, &world, &["icebox", "w1", "--drop-worktree"])?;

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
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn an_icebox_stops_every_running_app_whatever_its_when_and_closes_the_browser_panel() -> Res<()> {
    let server = Server::start("freeze-apps");
    session(&server)?;
    open_tab(&server, "w1");
    let world = world("frzapp")?;
    let records = world.root.join("w1/.overbridge/apps/app");
    let mut pids = Vec::new();

    for id in ["web", "job", "@browser"] {
        let record: Value = serde_json::from_str(&std::fs::read_to_string(
            records.join(format!("{id}.json")),
        )?)?;

        pids.push(record["pid"].as_u64().ok_or("pid")?);
    }
    assert!(process_alive(pids[0])?);

    let ran = run(&server, &world, &["icebox", "w1"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);

    for pid in pids {
        assert!(!process_alive(pid)?, "pid {pid} still runs");
    }
    assert_eq!(std::fs::read_dir(&records)?.count(), 0);
    assert_eq!(
        std::fs::read_to_string(world.root.join("stop.log"))?,
        "stop 4100\nstop job\n"
    );

    Ok(())
}
