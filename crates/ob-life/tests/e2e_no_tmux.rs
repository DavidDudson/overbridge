//! A workspace's life with no tmux: each command asks the server for the agent's session instead of a tab.

mod common;
mod fake_obd;

use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt as _;

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use fake_obd::FakeObd;
use ob_fs::gui_focus;
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// A multiplexer with no session: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn run(world: &World, obd: &FakeObd, words: &[&str]) -> Res<Ran> {
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let no_tmux = world.root.join("no-tmux").to_string_lossy().into_owned();

    drive_with(
        world,
        None,
        &words,
        &Client::new(NoTmux, Options::default()),
        Opts {
            extra: &[("PATH", no_tmux.as_str())],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

#[test]
fn with_no_server_it_says_how_to_open_the_tab() -> Res<()> {
    let world = world("add")?;
    let mux = Client::new(NoTmux, Options::default());
    let words = ["new".to_owned(), "fresh".to_owned()];

    let ran = drive(&world, None, &words, &mux, &[])?;

    assert_eq!(ran.out, "fresh");
    assert!(
        ran.err
            .ends_with("fresh has no tab outside tmux. Run `overbridge up` to open it"),
        "{}",
        ran.err
    );

    Ok(())
}

/// A shell outside any tmux session on a machine that has tmux.
fn with_tmux(world: &World, obd: &FakeObd, words: &[&str]) -> Res<Ran> {
    let bin = world.root.join("bin");
    std::fs::create_dir_all(&bin)?;
    std::fs::write(bin.join("tmux"), "#!/bin/sh\n")?;
    std::fs::set_permissions(bin.join("tmux"), Permissions::from_mode(0o755))?;
    let path = bin.to_string_lossy().into_owned();
    let words: Vec<String> = words.iter().map(|&word| word.to_owned()).collect();

    drive_with(
        world,
        None,
        &words,
        &Client::new(NoTmux, Options::default()),
        Opts {
            extra: &[("PATH", path.as_str())],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

#[test]
fn with_tmux_installed_a_plain_shell_leaves_the_server_and_the_window_alone() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh", "/session/workspace/fresh/reap"])?;
    let meta = world.root.join(".overbridge");

    let made = with_tmux(&world, &obd, &["new", "fresh"])?;
    gui_focus::show(&meta, None)?;
    with_tmux(&world, &obd, &["go", "fresh"])?;
    let iced = with_tmux(&world, &obd, &["icebox", "fresh"])?;

    assert_eq!(
        (made.code, iced.code, obd.typed(), gui_focus::asked(&meta)),
        (0, 0, Vec::new(), None),
        "{}",
        iced.err
    );

    Ok(())
}

#[test]
fn a_removal_that_fails_on_the_server_starts_the_agent_again() -> Res<()> {
    let world = world("rmfinishlocked")?;
    let obd = FakeObd::serving(&["/agent/ensure/w1", "/session/workspace/w1/reap"])?;

    let ran = run(&world, &obd, &["rm", "w1", "--background-finish"])?;

    let started = obd
        .typed()
        .iter()
        .any(|(path, _body)| path.ends_with("/ensure/w1"));
    assert_eq!((ran.code, started), (1, true), "{}", ran.err);

    Ok(())
}

#[test]
fn an_icebox_waiting_on_checks_is_refused_and_keeps_its_agent() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh", "/session/workspace/fresh/reap"])?;
    run(&world, &obd, &["new", "fresh"])?;

    let ran = run(&world, &obd, &["icebox", "fresh", "--wait-inbox"])?;

    let reaped = obd
        .typed()
        .iter()
        .any(|(path, _body)| path.ends_with("/reap"));
    assert_eq!((ran.code, reaped), (1, false), "{}", ran.err);
    assert!(ran.err.ends_with("nothing would wake it"), "{}", ran.err);

    Ok(())
}

#[test]
fn a_block_is_refused_and_keeps_its_agent() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&[
        "/agent/ensure/fresh",
        "/agent/ensure/other",
        "/session/workspace/fresh/reap",
    ])?;
    run(&world, &obd, &["new", "fresh"])?;
    run(&world, &obd, &["new", "other", "app"])?;

    let ran = run(&world, &obd, &["block", "fresh", "--on", "other"])?;

    let reaped = obd
        .typed()
        .iter()
        .any(|(path, _body)| path.ends_with("/reap"));
    assert_eq!((ran.code, reaped), (1, false), "{}", ran.err);
    assert!(ran.err.ends_with("nothing would wake it"), "{}", ran.err);

    Ok(())
}

#[test]
fn a_workspace_goes_from_creation_to_removal_on_the_server() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh", "/session/workspace/fresh/reap"])?;

    for words in [
        &["new", "fresh"][..],
        &["icebox", "fresh"],
        &["thaw", "fresh"],
        &["rm", "fresh", "--force"],
    ] {
        let ran = run(&world, &obd, words)?;

        assert_eq!(ran.code, 0, "{words:?}: {}", ran.err);
    }

    let asked: Vec<(String, String)> = obd.typed();
    let ensure = |body: &str| ("/agent/ensure/fresh".to_owned(), body.to_owned());
    let reap = ("/session/workspace/fresh/reap".to_owned(), String::new());

    assert_eq!(
        asked[..3],
        [
            ensure(r#"{"prompt":"","resume":false}"#),
            reap,
            ensure(r#"{"prompt":"/read-handoff","resume":true}"#),
        ]
    );

    Ok(())
}

#[test]
fn go_moves_the_open_window_and_says_when_none_is() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    let meta = world.root.join(".overbridge");
    run(&world, &obd, &["new", "fresh"])?;

    let closed = run(&world, &obd, &["go", "fresh"])?;
    gui_focus::show(&meta, None)?;
    let open = run(&world, &obd, &["go", "fresh"])?;

    assert_eq!(
        (closed.code, open.code, open.out.as_str()),
        (1, 0, "→ fresh")
    );
    assert!(closed.err.ends_with("no GUI is open"), "{}", closed.err);
    assert_eq!(
        gui_focus::asked(&meta).map(|ask| ask.ws),
        Some("fresh".to_owned())
    );

    Ok(())
}

/// `run` for a command obd feeds on stdin.
fn effect(world: &World, obd: &FakeObd, kind: &str, input: &str) -> Res<Ran> {
    let words = ["watch", "effect", kind].map(str::to_owned);
    let no_tmux = world.root.join("no-tmux").to_string_lossy().into_owned();

    drive_with(
        world,
        None,
        &words,
        &Client::new(NoTmux, Options::default()),
        Opts {
            extra: &[("PATH", no_tmux.as_str())],
            stdin: input,
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

/// The bodies sent to start `fresh` after its creation.
fn restarts(obd: &FakeObd) -> Vec<String> {
    obd.typed()
        .into_iter()
        .filter(|(path, _body)| path == "/agent/ensure/fresh")
        .skip(1)
        .map(|(_path, body)| body)
        .collect()
}

#[test]
fn a_watch_delivery_starts_an_ended_agent_on_the_task() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    run(&world, &obd, &["new", "fresh"])?;
    let input = r#"{"entry":{"repo":"app","slug":"o/app","branch":"feat/five","pr":5,"ws":"fresh","since":"2026-01-01T00:00:00.000Z","noticedAt":"2026-01-01T00:00:00.000Z"},"prompt":"fix CI"}"#;

    let ran = effect(&world, &obd, "deliver", input)?;

    assert_eq!(
        (ran.out.as_str(), restarts(&obd)),
        (
            r#"{"ok":true,"value":"reopened fresh's agent"}"#,
            vec![r#"{"prompt":"fix CI","resume":true}"#.to_owned()]
        ),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn an_inbox_event_starts_an_ended_agent() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/fresh"])?;
    run(&world, &obd, &["new", "fresh"])?;
    let inbox = world.root.join(".overbridge/inbox");
    let at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis()
        .saturating_sub(120_000);
    std::fs::create_dir_all(&inbox)?;
    std::fs::write(
        inbox.join("fresh.json"),
        format!(
            r#"{{"events":[{{"id":"e1","category":"review-feedback","priority":1,"atMs":{at},"summary":"review","body":"fix it"}}]}}"#
        ),
    )?;

    let ran = effect(&world, &obd, "inbox-wake", r#"{"ws":"fresh"}"#)?;

    assert_eq!(
        (ran.out.as_str(), restarts(&obd).len()),
        (r#"{"ok":true,"value":true}"#, 1),
        "{}",
        ran.err
    );

    Ok(())
}

#[test]
fn up_starts_the_orchestration_agents_on_the_server() -> Res<()> {
    let world = world("add")?;
    let obd = FakeObd::serving(&["/agent/ensure/@root", "/agent/ensure/@explore"])?;

    let ran = run(&world, &obd, &["up"])?;

    let asked: Vec<String> = obd.typed().into_iter().map(|(path, _body)| path).collect();
    assert_eq!(
        asked[..2],
        ["/agent/ensure/@root", "/agent/ensure/@explore"],
        "{}",
        ran.err
    );

    Ok(())
}
