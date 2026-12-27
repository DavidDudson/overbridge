//! A workspace's life with no tmux: each command asks the server for the agent's session instead of a tab.

mod common;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive, drive_with, world};
use fake_obd::FakeObd;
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
