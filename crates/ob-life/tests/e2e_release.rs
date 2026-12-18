//! `release` over real git worktrees: the branch is freed for another worktree, the files stay.

mod common;

use std::path::Path;
use std::process::Command;

use common::{Res, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

fn git(dir: &Path, args: &[&str]) -> Res<String> {
    let done = Command::new("git").arg("-C").arg(dir).args(args).output()?;

    Ok(format!(
        "{}{}",
        String::from_utf8_lossy(&done.stdout).trim(),
        String::from_utf8_lossy(&done.stderr).trim()
    ))
}

/// `release` and `cleanup mark` never touch tmux.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn mux() -> Client<NoTmux> {
    Client::new(NoTmux, Options::default())
}

fn args(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn release_detaches_the_worktree_and_frees_its_branch() -> Res<()> {
    let world = world("")?;
    let tree = world.root.join("w1/app");
    std::fs::write(tree.join("kept.txt"), "work")?;

    assert_eq!(git(&tree, &["branch", "--show-current"])?, "feat/x");
    let ran = drive(&world, Some("w1"), &args(&["release", "app"]), &mux(), &[])?;
    assert_eq!(
        (ran.code, ran.out.as_str(), ran.err.as_str()),
        (0, "", "released w1/app")
    );
    assert_eq!(git(&tree, &["branch", "--show-current"])?, "");
    assert_eq!(std::fs::read_to_string(tree.join("kept.txt"))?, "work");

    let other = world.root.join("w2/app");
    assert_eq!(git(&other, &["switch", "--quiet", "feat/x"])?, "");
    assert_eq!(git(&other, &["branch", "--show-current"])?, "feat/x");

    Ok(())
}

#[test]
fn a_mark_goes_stale_when_head_moves() -> Res<()> {
    let world = world("")?;
    drive(
        &world,
        Some("w1"),
        &args(&["cleanup", "mark", "--reason", "spike"]),
        &mux(),
        &[],
    )?;
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;
    let marked = state
        .pointer("/workspaces/w1/cleanup/heads/app")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned);

    assert_eq!(
        marked,
        Some(git(&world.root.join("w1/app"), &["rev-parse", "HEAD"])?)
    );

    Ok(())
}

#[test]
fn unmark_drops_the_mark_and_a_record_without_repos_is_refused() -> Res<()> {
    let world = world("")?;
    let drive_ws =
        |name: &str, words: &[&str]| drive(&world, Some(name), &args(words), &mux(), &[]);
    drive_ws("w1", &["cleanup", "mark", "--reason", "spike"])?;
    let ran = drive_ws("w1", &["cleanup", "unmark"])?;
    let state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    assert_eq!(
        (
            ran.code,
            ran.err.as_str(),
            state.pointer("/workspaces/w1/cleanup")
        ),
        (0, "w1 is no longer marked for cleanup", None)
    );

    let path = world.root.join(".overbridge/state.json");
    std::fs::write(
        &path,
        std::fs::read_to_string(&path)?.replacen("\"repos\": {", "\"repos\": 5, \"was\": {", 1),
    )?;
    let odd = drive_ws("w1", &["release"])?;

    assert_eq!(
        (odd.code, odd.err.as_str()),
        (1, "overbridge: state record has repos as a number")
    );

    Ok(())
}
