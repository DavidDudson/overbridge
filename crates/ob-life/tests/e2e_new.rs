//! `new` over a real bare clone, fixture root and fake obd: folder, state, trust, files, worktrees, the agent's start, and refusals that change nothing.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

fn new(world: &World, obd: Option<&FakeObd>, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?
        .to_string_lossy()
        .into_owned();
    let all: Vec<String> = std::iter::once("new")
        .chain(words.iter().copied())
        .map(str::to_owned)
        .collect();

    drive_with(
        world,
        None,
        &all,
        Opts {
            extra: &[
                ("HOME", home.as_str()),
                ("XDG_CACHE_HOME", "/nonexistent"),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
                ("OVERBRIDGE_PACKAGE", package.as_str()),
            ],
            obd: obd.map(|obd| &obd.api),
            ..Opts::default()
        },
    )
}

fn state(world: &World) -> Res<Value> {
    Ok(serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?)
}

#[test]
fn creates_the_workspace_with_worktrees_trust_and_starts_its_agent() -> Res<()> {
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    let world = world("add")?;
    let folder = world.root.join("fresh");

    let ran = new(&world, Some(&obd), &["fresh", "-r", "docs"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "fresh"));
    assert!(ran.err.contains("adding docs to fresh"), "{}", ran.err);
    assert!(folder.join("docs/.git").exists());
    assert!(folder.join("CLAUDE.md").is_file());
    assert!(folder.join(".claude/settings.json").is_file());
    assert_eq!(
        state(&world)?["workspaces"]["fresh"]["repos"],
        json!({"docs": {}})
    );
    assert_eq!(
        obd.typed(),
        [(
            "/agent/ensure/fresh".to_owned(),
            r#"{"prompt":"","resume":false}"#.to_owned()
        )]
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
fn refusals_say_why_and_change_nothing() -> Res<()> {
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    let world = world("add")?;
    let before = state(&world)?;

    for (words, want) in [
        (
            vec!["bad name"],
            "overbridge: invalid workspace name 'bad name'",
        ),
        (vec!["w1"], "overbridge: workspace 'w1' already exists"),
        (
            vec!["fresh", "-r", "nope"],
            "overbridge: unknown repo 'nope'. Register it with `overbridge repo add nope <url>`",
        ),
        (
            vec!["fresh", "--agent", "nope"],
            "overbridge: --agent: unknown agent \"nope\". Use one of claude",
        ),
    ] {
        let ran = new(&world, Some(&obd), &words)?;

        assert_eq!((ran.code, ran.err.as_str()), (1, want), "{words:?}");
    }
    assert_eq!(state(&world)?, before);
    assert!(!world.root.join("fresh").exists());
    assert_eq!(obd.typed(), Vec::<(String, String)>::new());

    Ok(())
}

#[test]
fn with_the_server_disabled_it_still_creates_the_workspace_and_says_no_agent_runs() -> Res<()> {
    let world = world("add")?;

    let ran = new(&world, None, &["fresh"])?;

    assert_eq!((ran.code, ran.out.as_str()), (0, "fresh"));
    assert_eq!(
        ran.err,
        "fresh: the server is disabled, so no agent runs. Unset OVERBRIDGE_NO_SERVER and run `overbridge up`"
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
                    gate.wait();
                    new(&world, None, &["race"])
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
