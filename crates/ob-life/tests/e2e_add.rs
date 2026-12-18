//! `add` over a real bare clone and fixture root: the worktree, the claim and the agent's files, then the refusal to add it twice.

mod common;

use common::{Res, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::Value;

/// A multiplexer with no session: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

#[test]
fn adds_a_worktree_claims_it_and_scaffolds_then_refuses_a_second_add() -> Res<()> {
    let world = world("add")?;
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let package = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let package = package.to_string_lossy().into_owned();
    let env = [
        ("HOME", home.as_str()),
        ("XDG_CACHE_HOME", "/nonexistent"),
        ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
        ("OVERBRIDGE_PACKAGE", package.as_str()),
    ];
    let mux = Client::new(NoTmux, Options::default());
    let args = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };

    let first = drive(
        &world,
        None,
        &args(&["add", "lib", "--ws", "w5"]),
        &mux,
        &env,
    )?;
    assert_eq!(first.code, 0, "{}", first.err);
    assert_eq!(first.out, "");
    assert!(first.err.contains("adding lib to w5"), "{}", first.err);
    assert!(world.root.join("w5/lib/.git").exists());

    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;
    assert_eq!(
        state["workspaces"]["w5"]["repos"]["lib"],
        serde_json::json!({})
    );
    let brief = std::fs::read_to_string(world.root.join("w5/CLAUDE.md"))?;
    assert!(brief.contains("lib"), "{brief}");
    assert!(world.root.join("w5/.claude/settings.json").is_file());

    let second = drive(
        &world,
        None,
        &args(&["add", "lib", "--ws", "w5"]),
        &mux,
        &env,
    )?;
    assert_eq!(second.code, 1);
    assert!(
        second.err.contains("lib is already in w5"),
        "{}",
        second.err
    );

    Ok(())
}
