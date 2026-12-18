//! `go` against a real tmux server and a fixture root: numbers follow the sidebar's order, not tmux's, and the Claude pane takes focus.

mod common;
mod tmux;

use common::{Ran, Res, drive, world};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

/// Windows `names` in order (the first holds the session), each with a pane titled `<name> · claude`.
fn open_tabs(server: &Server, names: &[&str]) -> Res<()> {
    for (index, name) in names.iter().enumerate() {
        let opened = if index == 0 {
            server.tmux(&[
                "new-session",
                "-d",
                "-P",
                "-F",
                "#{pane_id}",
                "-s",
                "ob",
                "-n",
                name,
                "-x",
                "200",
                "-y",
                "50",
                "cat",
            ])
        } else {
            server.tmux(&[
                "new-window",
                "-d",
                "-P",
                "-F",
                "#{pane_id}",
                "-t",
                "ob:",
                "-n",
                name,
                "cat",
            ])
        };
        if !opened.ok {
            return Err(format!("tmux could not open {name}: {}", opened.stderr).into());
        }
        let titled = server.tmux(&[
            "select-pane",
            "-t",
            opened.stdout.trim(),
            "-T",
            &format!("{name} · claude"),
        ]);
        if !titled.ok {
            return Err(format!("tmux could not title {name}: {}", titled.stderr).into());
        }
    }

    Ok(())
}

/// The window the session shows now.
fn shown(server: &Server) -> String {
    server
        .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
        .stdout
        .trim()
        .to_owned()
}

fn go(server: &Server, world: &common::World, words: &[&str]) -> Res<Ran> {
    let mut all = vec!["go"];
    all.extend_from_slice(words);

    drive(world, None, &args(&all), &server.client("ob"), &[])
}

#[test]
fn numbers_follow_the_sidebar_and_skip_an_iceboxed_workspace() -> Res<()> {
    let server = Server::start("numbers");
    // tmux lists w3 first, w4 (iceboxed, but still open) between, then w1 and w2
    open_tabs(&server, &["w3", "w4", "w1", "w2", "@root"])?;
    let world = world("go")?;

    for (number, want) in [("1", "w3"), ("2", "w1"), ("3", "w2")] {
        let ran = go(&server, &world, &[number])?;

        assert_eq!(
            (ran.code, ran.out.as_str()),
            (0, format!("→ {want}").as_str()),
            "go {number}: {}",
            ran.err
        );
        assert_eq!(shown(&server), want);
    }
    let past = go(&server, &world, &["4"])?;

    assert_eq!(
        (past.code, past.err.as_str()),
        (1, "overbridge: no workspace 4: 3 workspaces")
    );

    Ok(())
}

#[test]
fn a_workspace_being_removed_has_no_number_and_says_why() -> Res<()> {
    let server = Server::start("removing");
    open_tabs(&server, &["w1", "w2", "w3"])?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w1"]["removing"] =
        serde_json::json!({"since": "2026-01-01T00:00:00.000Z", "pid": std::process::id()});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let first = go(&server, &world, &["1"])?;
    let named = go(&server, &world, &["w1"])?;

    assert_eq!(first.out, "→ w2");
    assert_eq!(
        (named.code, named.err.as_str()),
        (1, "overbridge: no tab 'w1': w1 is being removed")
    );

    Ok(())
}

#[test]
fn review_environments_follow_the_main_list() -> Res<()> {
    let server = Server::start("sections");
    open_tabs(&server, &["w3", "w2", "w1"])?;
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w3"]["review"] = serde_json::json!({"pr": 1});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let order: Vec<String> = ["1", "2", "3"]
        .iter()
        .map(|number| go(&server, &world, &[number]).map(|ran| ran.out))
        .collect::<Res<_>>()?;

    assert_eq!(order, ["→ w2", "→ w1", "→ w3"]);

    Ok(())
}

#[test]
fn the_claude_pane_takes_focus_and_next_wraps_past_the_orchestration_tabs() -> Res<()> {
    let server = Server::start("focus");
    open_tabs(&server, &["@root", "w1", "w2", "w3"])?;
    let split = server.tmux(&["split-window", "-d", "-t", "ob:w1", "cat"]);
    assert!(split.ok, "{}", split.stderr);
    let world = world("go")?;

    let ran = go(&server, &world, &["w1"])?;
    let title = server
        .tmux(&["display-message", "-p", "-t", "ob:w1", "#{pane_title}"])
        .stdout;
    let next = go(&server, &world, &["next"])?;
    go(&server, &world, &["next"])?;
    let wrapped = go(&server, &world, &["next"])?;

    assert_eq!(ran.out, "→ w1");
    assert_eq!(title.trim(), "w1 · claude");
    assert_eq!(
        (
            next.out.as_str(),
            wrapped.out.as_str(),
            wrapped.err.as_str()
        ),
        ("→ w2", "→ @root", "")
    );

    Ok(())
}

#[test]
fn next_switches_to_the_waiting_tab_and_wraps_past_the_current_one() -> Res<()> {
    let server = Server::start("attention");
    open_tabs(&server, &["@root", "w1", "w2", "w3"])?;
    let world = world("go")?;
    let agent = world.root.join(".overbridge/agent");
    std::fs::create_dir_all(&agent)?;
    // a far-future time never goes stale
    for tab in ["w1", "w3"] {
        std::fs::write(
            agent.join(format!("{tab}.json")),
            r#"{"state":"waiting","at":4102444800000}"#,
        )?;
    }
    let first = drive(&world, None, &args(&["next"]), &server.client("ob"), &[])?;
    let on_first = shown(&server);
    let second = drive(&world, None, &args(&["next"]), &server.client("ob"), &[])?;
    let on_second = shown(&server);
    let third = drive(&world, None, &args(&["next"]), &server.client("ob"), &[])?;

    assert_eq!(
        (first.out.as_str(), on_first.as_str(), first.err.as_str()),
        ("→ w1", "w1", "")
    );
    assert_eq!((second.out.as_str(), on_second.as_str()), ("→ w3", "w3"));
    assert_eq!(
        (third.out.as_str(), shown(&server).as_str()),
        ("→ w1", "w1")
    );

    Ok(())
}
