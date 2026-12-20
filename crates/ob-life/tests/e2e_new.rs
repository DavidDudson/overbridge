//! `new` over a real bare clone, fixture root and tmux server: the folder, state, trust, files, worktrees and the background tab, then what it
//! refuses before changing anything.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tmux::{Server, args};

/// A multiplexer with no session: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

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

fn new(world: &World, mux: &dyn ob_life::Session, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let own = fake_self(world)?;
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let agy_settings = format!("{root}/agy-settings.json");
    let mut all = vec!["new"];
    all.extend_from_slice(words);

    drive(
        world,
        None,
        &args(&all),
        mux,
        &[
            ("HOME", home.as_str()),
            ("XDG_CACHE_HOME", "/nonexistent"),
            ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ("OVERBRIDGE_PACKAGE", package.as_str()),
            ("OVERBRIDGE_SELF", own.as_str()),
            ("OVERBRIDGE_AGY_SETTINGS", agy_settings.as_str()),
            ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
        ],
    )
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

#[test]
fn creates_the_workspace_with_worktrees_trust_and_a_background_tab() -> Res<()> {
    let server = Server::start("new");
    session(&server)?;
    let world = world("add")?;
    let folder = world.root.join("fresh");

    let ran = new(&world, &server.client("ob"), &["fresh", "-r", "docs"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "fresh"));
    assert!(ran.err.contains("adding docs to fresh"), "{}", ran.err);
    assert!(folder.join("docs/.git").exists());
    assert!(folder.join("CLAUDE.md").is_file());
    assert!(folder.join(".claude/settings.json").is_file());
    assert_eq!(
        state(&world)?["workspaces"]["fresh"]["repos"],
        json!({"docs": {}})
    );
    assert_eq!(windows(&server), ["@root", "fresh"]);
    assert_eq!(
        server
            .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
            .stdout
            .trim(),
        "@root"
    );
    let trusted: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join("claude-config/.claude.json"),
    )?)?;
    assert_eq!(
        trusted["projects"][folder.to_string_lossy().as_ref()],
        json!({"hasTrustDialogAccepted": true})
    );

    Ok(())
}

#[test]
fn an_agy_workspace_is_recorded_and_trusted_by_agy() -> Res<()> {
    let server = Server::start("new-agy");
    session(&server)?;
    let world = world("add")?;

    let ran = new(&world, &server.client("ob"), &["fresh", "--agent", "agy"])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(state(&world)?["workspaces"]["fresh"]["agent"], "agy");
    let settings: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join("agy-settings.json"),
    )?)?;
    assert_eq!(
        settings["trustedWorkspaces"],
        json!([world.root.join("fresh").to_string_lossy()])
    );
    assert!(world.root.join("fresh/AGENTS.md").is_file());

    Ok(())
}

#[test]
fn refusals_say_why_and_change_nothing() -> Res<()> {
    let server = Server::start("new-refused");
    session(&server)?;
    let world = world("add")?;
    let before = state(&world)?;
    let client = server.client("ob");

    for (words, want) in [
        (
            vec!["bad name"],
            "overbridge: invalid workspace name 'bad name'",
        ),
        (vec!["w1"], "overbridge: workspace 'w1' already exists"),
        (
            vec!["fresh", "-r", "nope"],
            "overbridge: unknown repo 'nope'; register it with `overbridge repo add nope <url>`",
        ),
        (
            vec!["fresh", "--agent", "nope"],
            "overbridge: --agent: unknown agent \"nope\"; use one of claude, agy",
        ),
    ] {
        let ran = new(&world, &client, &words)?;

        assert_eq!((ran.code, ran.err.as_str()), (1, want), "{words:?}");
    }
    assert_eq!(state(&world)?, before);
    assert!(!world.root.join("fresh").exists());
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn outside_tmux_it_still_creates_the_workspace_and_says_how_to_open_its_tab() -> Res<()> {
    let world = world("add")?;
    let mux = Client::new(NoTmux, Options::default());

    let ran = new(&world, &mux, &["fresh"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "fresh"));
    assert_eq!(
        ran.err,
        "fresh has no tab outside tmux; run `overbridge up` to open it"
    );
    assert!(state(&world)?["workspaces"]["fresh"].is_object());

    Ok(())
}

#[test]
fn creates_of_one_name_at_once_make_one_workspace() -> Res<()> {
    let world = world("add")?;
    let gate = std::sync::Barrier::new(6);

    let codes: Vec<(i32, String)> = std::thread::scope(|scope| {
        let runs: Vec<_> = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    let mux = Client::new(NoTmux, Options::default());
                    gate.wait();
                    new(&world, &mux, &["race"])
                        .map(|ran| (ran.code, ran.err))
                        .map_err(|fault| fault.to_string())
                })
            })
            .collect();

        runs.into_iter()
            .map(|run| run.join().expect("thread"))
            .collect::<Result<_, _>>()
    })?;
    let made = codes.iter().filter(|(code, _)| *code == 0).count();
    let refused = codes
        .iter()
        .filter(|(code, err)| *code == 1 && err == "overbridge: workspace 'race' already exists")
        .count();

    assert_eq!((made, refused), (1, 5), "{codes:?}");
    assert!(state(&world)?["workspaces"]["race"].is_object());

    Ok(())
}
