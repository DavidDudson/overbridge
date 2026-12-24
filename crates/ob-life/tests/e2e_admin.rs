//! `admin start` over a real bare clone, fixture root and tmux server: the admin workspace, its mark and background tab, then what it refuses
//! before changing anything.

mod common;
mod tmux;

use std::os::unix::fs::PermissionsExt as _;

use common::{Ran, Res, World, drive, world};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};
use tmux::{Server, args};

const USAGE: &str = "overbridge: usage: overbridge admin start [name] [-r repo]... (the workspace is named admin-<name>; run it yourself, outside any agent)";
const REFUSED: &str = "overbridge: overbridge admin: only the user starts an admin workspace. Run this from a terminal outside Claude.";

/// A program for the panes to run in place of overbridge, so none exits and takes its tab with it.
fn fake_self(world: &World) -> Res<String> {
    let path = world.root.join("fake-ob");
    if !path.exists() {
        std::fs::write(&path, "#!/bin/sh\nexec sleep 60\n")?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755))?;
    }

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

/// `admin <words>` as `bound`, with `extra` set in its environment.
fn admin(
    world: &World,
    server: &Server,
    bound: Option<&str>,
    words: &[&str],
    extra: &[(&str, &str)],
) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let own = fake_self(world)?;
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let mut all = vec!["admin"];
    all.extend_from_slice(words);
    let mut vars = vec![
        ("HOME", home.as_str()),
        ("XDG_CACHE_HOME", "/nonexistent"),
        ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
        ("OVERBRIDGE_PACKAGE", package.as_str()),
        ("OVERBRIDGE_SELF", own.as_str()),
        ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
    ];
    vars.extend_from_slice(extra);

    drive(world, bound, &args(&all), &server.client("ob"), &vars)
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
fn start_creates_a_marked_admin_workspace_and_opens_its_tab() -> Res<()> {
    let server = Server::start("admin");
    session(&server)?;
    let world = world("add")?;

    let ran = admin(&world, &server, None, &["start", "home", "-r", "docs"], &[])?;

    assert_eq!(
        (ran.code, ran.out.as_str()),
        (0, "admin-home"),
        "{}",
        ran.err
    );
    let record = &state(&world)?["workspaces"]["admin-home"];
    let since = record["admin"]["since"].as_str().ok_or("no admin mark")?;
    assert!(
        regex::Regex::new(r"^20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d\.\d{3}Z$")?.is_match(since),
        "{since}"
    );
    assert_eq!(record["repos"], json!({"docs": {}}));
    assert_eq!(record.get("agent"), None);
    assert!(world.root.join("admin-home/docs/.git").exists());
    assert!(world.root.join("admin-home/CLAUDE.md").is_file());
    assert_eq!(windows(&server), ["@root", "admin-home"]);

    Ok(())
}

#[test]
fn the_name_is_prefixed_once_and_defaults_to_home() -> Res<()> {
    let server = Server::start("admin-names");
    session(&server)?;
    let world = world("add")?;

    for (words, want) in [
        (vec!["start"], "admin-home"),
        (vec!["start", "nix"], "admin-nix"),
        (
            vec!["start", "admin-tools", "--repo", "docs"],
            "admin-tools",
        ),
    ] {
        let ran = admin(&world, &server, None, &words, &[])?;

        assert_eq!(
            (ran.code, ran.out.as_str()),
            (0, want),
            "{words:?}: {}",
            ran.err
        );
        assert!(state(&world)?["workspaces"][want]["admin"].is_object());
    }
    assert_eq!(
        windows(&server),
        ["@root", "admin-home", "admin-nix", "admin-tools"]
    );

    Ok(())
}

#[test]
fn a_supervisor_above_the_process_is_an_agent() -> Res<()> {
    let server = Server::start("admin-supervised");
    session(&server)?;
    let world = world("add")?;
    let before = state(&world)?;
    let own = std::process::id();
    ob_pty::supervise::write_launcher(
        &world.root.join(".overbridge"),
        "w1",
        ob_pty::supervise::Launcher {
            pid: own,
            child: own,
        },
    )?;

    let ran = admin(&world, &server, None, &["start", "x"], &[])?;

    assert_eq!((ran.code, ran.err.as_str()), (1, REFUSED));
    assert_eq!(state(&world)?, before);
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}

#[test]
fn an_agent_and_bad_usage_start_nothing() -> Res<()> {
    let server = Server::start("admin-refused");
    session(&server)?;
    let world = world("add")?;
    let before = state(&world)?;

    for (bound, extra, words, want) in [
        (Some("w1"), vec![], vec!["start", "x"], REFUSED),
        (None, vec![("CLAUDECODE", "1")], vec!["start", "x"], REFUSED),
        (Some("w1"), vec![], vec!["stop"], REFUSED),
        (None, vec![], vec![], USAGE),
        (None, vec![], vec!["stop"], USAGE),
        (None, vec![], vec!["start", "a", "b"], USAGE),
        (None, vec![], vec!["start", "-r"], USAGE),
        (None, vec![], vec!["start", "--x"], USAGE),
        (
            None,
            vec![],
            vec!["start", "x", "-r", "nope"],
            "overbridge: unknown repo 'nope'; register it with `overbridge repo add nope <url>`",
        ),
    ] {
        let ran = admin(&world, &server, bound, &words, &extra)?;

        assert_eq!((ran.code, ran.err.as_str()), (1, want), "{words:?}");
    }
    assert_eq!(state(&world)?, before);
    assert!(!world.root.join("admin-x").exists());
    assert_eq!(windows(&server), ["@root"]);

    Ok(())
}
