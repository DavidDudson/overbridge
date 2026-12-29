//! The workspaces `up` starts agents for: every one not iceboxed, in collation order, and none on a bad `repos.toml`.

#[expect(dead_code, reason = "this binary runs every command with options")]
mod common;
mod exe;
mod fake_obd;

use common::{Opts, Ran, Res, World, drive_with, world};
use fake_obd::FakeObd;
use pretty_assertions::assert_eq;

const ASKED: [&str; 12] = [
    "/agent/ensure/@root",
    "/agent/ensure/5",
    "/agent/ensure/05",
    "/agent/ensure/a_b",
    "/agent/ensure/a-b",
    "/agent/ensure/a.b",
    "/agent/ensure/w1",
    "/agent/ensure/w01",
    "/agent/ensure/w2",
    "/agent/ensure/w2x",
    "/agent/ensure/w3",
    "/agent/ensure/W10",
];

fn up(world: &World, obd: &FakeObd) -> Res<Ran> {
    let window = world.root.join("fake-gui");
    exe::write(&window, "#!/bin/sh\nexit 0\n")?;
    let window = window.to_string_lossy().into_owned();
    let home = world.root.join("home").to_string_lossy().into_owned();

    drive_with(
        world,
        None,
        &["up".to_owned()],
        Opts {
            extra: &[
                ("OVERBRIDGE_GUI_BIN", window.as_str()),
                ("HOME", home.as_str()),
                ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
            ],
            obd: Some(&obd.api),
            ..Opts::default()
        },
    )
}

#[test]
fn agents_start_in_collation_order_and_the_iceboxed_one_is_left_out() -> Res<()> {
    let obd = FakeObd::serving(&ASKED)?;
    let world = world("layoutnames")?;

    let ran = up(&world, &obd)?;

    let asked: Vec<String> = obd.typed().into_iter().map(|(path, _body)| path).collect();
    assert_eq!(asked, ASKED, "{}", ran.err);

    Ok(())
}

#[test]
fn a_repos_toml_that_does_not_parse_starts_no_agent() -> Res<()> {
    let obd = FakeObd::serving(&ASKED)?;
    let world = world("layout")?;
    let repos = world.root.join("repos.toml");
    let mut text = std::fs::read_to_string(&repos)?;
    text.push_str("[sidebar\n");
    std::fs::write(&repos, text)?;

    let ran = up(&world, &obd)?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (
            1,
            "",
            "overbridge: repos.toml: unclosed table, expected `]`"
        )
    );
    assert_eq!(obd.typed(), []);

    Ok(())
}
