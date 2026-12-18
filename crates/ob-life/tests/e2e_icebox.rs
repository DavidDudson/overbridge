//! `icebox`, `block`, `relaunch` and `model` against a real tmux server and a fixture root: the workspace is marked, its handoff written and its tab closed.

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
fn a_blocked_workspace_records_what_it_waits_on_and_the_handoff_says_so() -> Res<()> {
    let server = Server::start("block");
    session(&server)?;
    assert!(
        server
            .tmux(&["new-window", "-d", "-t", "ob", "-n", "w2", "cat"])
            .ok
    );
    let world = world("go")?;
    pushed(&world)?;

    let ran = run(&server, &world, &["block", "w2", "--on", "w1"])?;
    let mark = state(&world)?["workspaces"]["w2"]["iceboxed"].clone();
    let handoff = mark["handoff"].as_str().unwrap_or_default().to_owned();
    let text = std::fs::read_to_string(&handoff)?;

    assert_eq!(ran.code, 0);
    assert_eq!(
        ran.out,
        format!("blocked w2 on w1; handoff at {handoff}; it thaws when w1 merges")
    );
    assert_eq!(mark["reason"], "blocked");
    assert_eq!(
        mark["blocked"],
        serde_json::json!({"on": {"ws": "w1", "repo": "app", "branch": "feat/x"}})
    );
    assert!(
        text.contains("You are blocked on w1 (app:feat/x); overbridge thaws you when it merges."),
        "{text}"
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn a_block_that_would_never_thaw_is_refused() -> Res<()> {
    let server = Server::start("block-refused");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;
    assert_eq!(
        run(&server, &world, &["block", "w1", "--on", "w3"])?.code,
        0
    );
    let file = world.root.join(".overbridge/state.json");
    let before = std::fs::read_to_string(&file)?;
    let said = |ran: Ran| (ran.code, ran.err);
    let agent = [("CLAUDECODE", "1"), ("OVERBRIDGE_NAME", "w2")];

    let own = run(&server, &world, &["block", "w2", "--on", "w2"])?;
    let cycle = run(&server, &world, &["block", "w3", "--on", "w1"])?;
    let again = run(&server, &world, &["block", "w1", "--on", "w2"])?;
    let other = run_as(&server, &world, &["block", "w3", "--on", "w2"], &agent)?;
    let usage = run(&server, &world, &["block", "w2"])?;
    let by_pr = run(&server, &world, &["block", "w2", "--on-pr", "acme/app#4"])?;

    assert_eq!(
        said(own),
        (1, "overbridge: w2 cannot be blocked on itself".to_owned())
    );
    assert_eq!(
        said(cycle),
        (
            1,
            "overbridge: w1 is itself waiting on w3: a cycle would never thaw".to_owned()
        )
    );
    assert_eq!(
        said(again),
        (1, "overbridge: w1 is already blocked".to_owned())
    );
    assert_eq!(
        said(other),
        (
            1,
            "overbridge: an agent can block only its own workspace".to_owned()
        )
    );
    assert_eq!(
        said(usage),
        (
            1,
            "overbridge: usage: overbridge block <name> --on <workspace> | --on-pr <owner/name#n|PR url>"
                .to_owned()
        )
    );
    assert_eq!(by_pr.code, -1);
    assert_eq!(std::fs::read_to_string(&file)?, before);

    Ok(())
}

#[test]
fn a_model_switch_stores_the_launch_and_writes_a_relaunch_handoff() -> Res<()> {
    let server = Server::start("model");
    session(&server)?;
    let world = world("go")?;
    pushed(&world)?;

    let ran = run_as(
        &server,
        &world,
        &["model", "w1", "opus"],
        &[("OVERBRIDGE_NO_AGENT_CHECK", "1")],
    )?;
    let after = state(&world)?;
    let launch = &after["workspaces"]["w1"]["launch"];
    let out = ran.out.clone();
    let handoff = out
        .strip_prefix("relaunching w1 on opus; handoff at ")
        .unwrap_or_default();
    let text = std::fs::read_to_string(handoff)?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(launch["args"], serde_json::json!(["--model", "opus"]));
    assert!(handoff.ends_with("-relaunch.md"), "{handoff}");
    assert!(
        text.contains("`overbridge model w1 opus` restarted the agent on opus"),
        "{text}"
    );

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
            .contains("w4 is iceboxed; `overbridge thaw w4` starts its agent"),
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
