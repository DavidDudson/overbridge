//! `thaw` against a real tmux server and a fixture root: the workspace leaves the icebox and its tab opens continuing the agent.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::Value;
use tmux::{Server, args};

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

fn run(server: &Server, world: &World, words: &[&str]) -> Res<Ran> {
    let own = fake_self(world)?;

    drive(
        world,
        None,
        &args(words),
        &server.client("ob"),
        &[
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
        ],
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

fn starts(server: &Server, tab: &str) -> String {
    server
        .tmux(&[
            "list-panes",
            "-t",
            &format!("ob:{tab}"),
            "-F",
            "#{pane_start_command}",
        ])
        .stdout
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
fn a_thawed_workspace_leaves_the_icebox_and_its_agent_continues_on_the_handoff() -> Res<()> {
    let server = Server::start("thaw");
    session(&server)?;
    let world = world("go")?;

    let ran = run(&server, &world, &["thaw", "w4", "--prompt", "go on"])?;
    let after = state(&world)?;
    let keys: Vec<&String> = after["workspaces"]["w4"]
        .as_object()
        .map_or_default(|record| record.keys().collect());

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "", "w4 thawed")
    );
    assert_eq!(keys, ["created", "repos", "agent"]);
    assert_eq!(windows(&server), ["@root", "w4"]);
    assert!(
        starts(&server, "w4").contains("claude w4 -- --continue -- '/read-handoff --then go on'"),
        "{}",
        starts(&server, "w4")
    );

    Ok(())
}

#[test]
fn asking_for_the_tab_of_an_iceboxed_workspace_thaws_it() -> Res<()> {
    let server = Server::start("tab");
    session(&server)?;
    let world = world("go")?;

    let ran = run(&server, &world, &["tab", "w4"])?;

    assert_eq!((ran.code, ran.err.as_str()), (0, "w4 thawed"));
    assert_eq!(state(&world)?["workspaces"]["w4"].get("iceboxed"), None);
    assert!(starts(&server, "w4").contains("claude w4 -- --continue -- /read-handoff"));

    Ok(())
}

#[test]
fn a_workspace_that_is_not_iceboxed_is_refused_and_dropped_worktrees_are_left_to_typescript()
-> Res<()> {
    let server = Server::start("refused");
    session(&server)?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut doc = state(&world)?;
    doc["workspaces"]["w4"]["iceboxed"]["dropped"] = serde_json::json!([{"repo": "app"}]);
    std::fs::write(&file, serde_json::to_string(&doc)?)?;
    let before = std::fs::read_to_string(&file)?;

    let warm = run(&server, &world, &["thaw", "w1"])?;
    let dropped = run(&server, &world, &["thaw", "w4"])?;
    let usage = run(&server, &world, &["thaw"])?;

    assert_eq!(
        (warm.code, warm.err.as_str()),
        (1, "overbridge: w1 is not iceboxed")
    );
    assert_eq!(dropped.code, -1);
    assert_eq!(
        (usage.code, usage.err.as_str()),
        (
            1,
            "overbridge: usage: overbridge thaw <name> [--prompt text]"
        )
    );
    assert_eq!(std::fs::read_to_string(&file)?, before);
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}
