//! `layout` against a real tmux server: the script it prints builds every tab, in the sidebar's order, and a bad `repos.toml` stops it.

mod common;
mod tmux;

use common::{Res, World, drive, world};
use pretty_assertions::assert_eq;
use tmux::{Server, args};

/// `layout`'s script sourced into a fresh server the way `up` starts one; the panes run `tail`, which stays open.
fn build(server: &Server, world: &World) -> Res<()> {
    let ran = drive(
        world,
        None,
        &args(&["layout"]),
        &server.client("ob"),
        &[
            // The trailing -- keeps tail from parsing the pane's arguments as options.
            ("OVERBRIDGE_SELF", "tail -f /dev/null --"),
            ("OVERBRIDGE_SESSION", "ob"),
        ],
    )?;
    assert_eq!(ran.code, 0, "{}", ran.err);
    let script = world.root.join("layout.tmux");
    std::fs::write(&script, ran.out)?;
    let path = script.to_string_lossy().into_owned();
    let sourced = server.tmux(&["start-server", ";", "source-file", &path]);
    assert!(sourced.ok, "{}", sourced.stderr);

    Ok(())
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
fn every_tab_opens_with_its_panes_and_the_iceboxed_one_is_left_out() -> Res<()> {
    let server = Server::start("tabs");
    let world = world("layout")?;
    build(&server, &world)?;
    let mut panes: Vec<String> = server
        .tmux(&["list-panes", "-t", "ob:w1", "-F", "#{pane_title}"])
        .stdout
        .lines()
        .map(str::to_owned)
        .collect();
    panes.sort();
    let shown = server
        .tmux(&["display-message", "-p", "-t", "ob", "#{window_name}"])
        .stdout;

    assert_eq!(
        windows(&server),
        [
            "@root",
            "@work",
            "@prs",
            "@requests",
            "@local-review",
            "@perf",
            "@explore",
            "w1",
            "w2",
            "w3"
        ]
    );
    assert_eq!(
        panes,
        ["sidebar", "top", "w1 · claude", "w1 · diff", "w1 · turns"]
    );
    assert_eq!(shown.trim(), "@root");

    Ok(())
}

#[test]
fn names_with_punctuation_and_leading_zeros_open_in_the_collation_order() -> Res<()> {
    let server = Server::start("names");
    let world = world("layoutnames")?;
    build(&server, &world)?;

    assert_eq!(
        windows(&server)[7..],
        [
            "5", "05", "a_b", "a-b", "a.b", "w1", "w01", "w2", "w2x", "w3", "W10"
        ]
    );

    Ok(())
}

#[test]
fn a_repos_toml_that_does_not_parse_stops_the_script() -> Res<()> {
    let server = Server::start("malformed");
    let world = world("layout")?;
    let repos = world.root.join("repos.toml");
    let mut text = std::fs::read_to_string(&repos)?;
    text.push_str("[sidebar\n");
    std::fs::write(&repos, text)?;

    let ran = drive(&world, None, &args(&["layout"]), &server.client("ob"), &[])?;

    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (
            1,
            "",
            "layout: generated tmux script\noverbridge: repos.toml: unclosed table, expected `]`"
        )
    );

    Ok(())
}
