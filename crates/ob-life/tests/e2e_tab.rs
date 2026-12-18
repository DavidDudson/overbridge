//! `tab` against a real tmux server and a fixture root: it opens a workspace's tab with its panes, or shows the one it has.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

/// A program for the panes to run in place of overbridge, so none exits and takes its tab with it.
fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    std::fs::write(&path, "#!/bin/sh\nexec sleep 60\n")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;

    Ok(path.to_string_lossy().into_owned())
}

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

fn tab(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    let mut all = vec!["tab"];
    all.extend_from_slice(words);
    let own = fake_self(world)?;

    drive(
        world,
        None,
        &args(&all),
        &server.client("ob"),
        &[
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
        ],
    )
}

fn shown(server: &Server) -> String {
    server
        .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
        .stdout
        .trim()
        .to_owned()
}

fn windows(server: &Server) -> Vec<String> {
    server
        .tmux(&["list-windows", "-t", "ob", "-F", "#{window_name}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_workspace_without_a_tab_gets_one_with_its_panes_and_focus() -> Res<()> {
    let server = Server::start("open");
    session(&server)?;
    let world = world("go")?;

    let ran = tab(&server, &world, &["w1", "--prompt", "do the thing"])?;
    let mut titles: Vec<String> = server
        .tmux(&["list-panes", "-t", "ob:w1", "-F", "#{pane_title}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect();
    titles.sort();
    let starts = server
        .tmux(&["list-panes", "-t", "ob:w1", "-F", "#{pane_start_command}"])
        .stdout;

    assert_eq!((ran.code, ran.out.as_str(), ran.err.as_str()), (0, "", ""));
    assert_eq!(windows(&server), ["@root", "w1"]);
    assert_eq!(shown(&server), "w1");
    assert_eq!(
        titles,
        ["sidebar", "top", "w1 · claude", "w1 · diff", "w1 · turns"]
    );
    assert!(
        starts.contains("claude w1 -- -- 'do the thing'"),
        "no agent command with the prompt in: {starts}"
    );

    Ok(())
}

#[test]
fn a_workspace_with_a_tab_is_shown_and_a_prompt_is_not_sent() -> Res<()> {
    let server = Server::start("show");
    session(&server)?;
    let world = world("go")?;
    tab(&server, &world, &["w1"])?;
    let back = server.tmux(&["select-window", "-t", "ob:0"]);

    let ran = tab(&server, &world, &["w1", "--prompt", "again"])?;

    assert!(back.ok, "{}", back.stderr);
    assert_eq!(
        (ran.code, ran.err.as_str()),
        (0, "w1 already has a tab; prompt not sent")
    );
    assert_eq!(shown(&server), "w1");
    assert_eq!(windows(&server), ["@root", "w1"]);

    Ok(())
}

#[test]
fn an_iceboxed_workspace_is_left_to_thaw_and_unknown_or_removed_ones_say_so() -> Res<()> {
    let server = Server::start("refused");
    session(&server)?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w2"]["removing"] =
        serde_json::json!({"since": "2026-01-01T00:00:00.000Z", "pid": std::process::id()});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let iceboxed = tab(&server, &world, &["w4"])?;
    let unknown = tab(&server, &world, &["nope"])?;
    let removing = tab(&server, &world, &["w2"])?;
    let none = tab(&server, &world, &[])?;

    assert_eq!(iceboxed.code, -1);
    assert_eq!(
        (unknown.code, unknown.err.as_str()),
        (1, "overbridge: no workspace 'nope'")
    );
    assert_eq!(
        (removing.code, removing.err.as_str()),
        (
            1,
            "overbridge: w2 is being removed, so it gets no tab; once it is gone its claims are free"
        )
    );
    assert_eq!(
        (none.code, none.err.as_str()),
        (
            1,
            "overbridge: usage: overbridge tab <name> [--prompt text]"
        )
    );
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}
