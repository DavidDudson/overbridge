//! `admin start` over a real bare clone and fixture root: the workspace, its mark, its agent and pre-change
//! refusals.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const USAGE: &str = "overbridge: usage: overbridge admin start [name] [-r repo]... (the workspace is named admin-<name>. Run it yourself, outside any agent)";
const REFUSED: &str = "overbridge: overbridge admin: only the user starts an admin workspace. Run this from a terminal outside Claude.";

/// `admin <words>` as `bound`, with `extra` set in its environment.
fn admin(
    world: &World,
    obd: &FakeObd,
    bound: Option<&str>,
    words: &[&str],
    extra: &[(&str, &str)],
) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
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
        ("OVERBRIDGE_NO_AGENT_CHECK", "1"),
    ];
    vars.extend_from_slice(extra);

    let all: Vec<String> = all.iter().map(|word| (*word).to_owned()).collect();

    drive_with(
        world,
        bound,
        &all,
        Opts {
            extra: &vars,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

/// An obd that can start the agents these tests ask for.
fn obd() -> Res<FakeObd> {
    Ok(FakeObd::serving(&[
        "/agent/ensure/admin-home",
        "/agent/ensure/admin-nix",
        "/agent/ensure/admin-tools",
        "/agent/ensure/admin-x",
    ])?)
}

/// The agents obd was asked to start, in order.
fn started(obd: &FakeObd) -> Vec<String> {
    obd.typed().into_iter().map(|(path, _body)| path).collect()
}

#[test]
fn start_creates_a_marked_admin_workspace_and_starts_its_agent() -> Res<()> {
    let obd = obd()?;
    let world = world("add")?;

    let ran = admin(&world, &obd, None, &["start", "home", "-r", "docs"], &[])?;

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
    assert_eq!(
        obd.typed(),
        [(
            "/agent/ensure/admin-home".to_owned(),
            r#"{"prompt":"","resume":false}"#.to_owned()
        )]
    );

    Ok(())
}

#[test]
fn the_name_is_prefixed_once_and_defaults_to_home() -> Res<()> {
    let obd = obd()?;
    let world = world("add")?;

    for (words, want) in [
        (vec!["start"], "admin-home"),
        (vec!["start", "nix"], "admin-nix"),
        (
            vec!["start", "admin-tools", "--repo", "docs"],
            "admin-tools",
        ),
    ] {
        let ran = admin(&world, &obd, None, &words, &[])?;

        assert_eq!(
            (ran.code, ran.out.as_str()),
            (0, want),
            "{words:?}: {}",
            ran.err
        );
        assert!(state(&world)?["workspaces"][want]["admin"].is_object());
    }
    assert_eq!(
        started(&obd),
        [
            "/agent/ensure/admin-home",
            "/agent/ensure/admin-nix",
            "/agent/ensure/admin-tools"
        ]
    );

    Ok(())
}

#[test]
fn a_supervisor_above_the_process_is_an_agent() -> Res<()> {
    let obd = obd()?;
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

    let ran = admin(&world, &obd, None, &["start", "x"], &[])?;

    assert_eq!((ran.code, ran.err.as_str()), (1, REFUSED));
    assert_eq!(state(&world)?, before);
    assert_eq!(started(&obd), Vec::<String>::new());

    Ok(())
}

#[test]
fn an_agent_and_bad_usage_start_nothing() -> Res<()> {
    let obd = obd()?;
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
            "overbridge: unknown repo 'nope'. Register it with `overbridge repo add nope <url>`",
        ),
    ] {
        let ran = admin(&world, &obd, bound, &words, &extra)?;

        assert_eq!((ran.code, ran.err.as_str()), (1, want), "{words:?}");
    }
    assert_eq!(state(&world)?, before);
    assert!(!world.root.join("admin-x").exists());
    assert_eq!(started(&obd), Vec::<String>::new());

    Ok(())
}
