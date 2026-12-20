//! `agent-spawn-spec` refusals; the spec it prints is pinned by `agent_invocation.rs`, whose golden was recorded from the TypeScript `agentSpawnSpec`.

mod common;

use common::{Res, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// No tmux server: a spec is built without a multiplexer.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

fn spec(words: &[&str]) -> Res<(i32, String, bool)> {
    let world = world("spawnspec")?;
    let mux = Client::new(NoTmux, Options::default());
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let ran = drive(&world, None, &words, &mux, &[])?;

    Ok((ran.code, ran.err.trim().to_owned(), ran.out.is_empty()))
}

#[test]
fn a_missing_or_extra_name_is_a_usage_error() -> Res<()> {
    let usage = "overbridge: usage: overbridge agent-spawn-spec <name>".to_owned();

    assert_eq!(spec(&["agent-spawn-spec"])?, (1, usage.clone(), true));
    assert_eq!(spec(&["agent-spawn-spec", "a", "b"])?, (1, usage, true));

    Ok(())
}

#[test]
fn the_explore_tab_runs_the_explore_pane_in_the_root() -> Res<()> {
    let world = world("spawnexplore")?;
    let mux = Client::new(NoTmux, Options::default());
    let words = vec!["agent-spawn-spec".to_owned(), "@explore".to_owned()];
    let ran = drive(&world, None, &words, &mux, &[])?;
    let spec: serde_json::Value = serde_json::from_str(ran.out.trim())?;

    assert_eq!(
        (ran.code, spec["argv"].clone(), spec["env"].clone()),
        (
            0,
            serde_json::json!(["overbridge", "explore"]),
            serde_json::json!({})
        )
    );

    Ok(())
}

#[test]
fn an_unknown_workspace_prints_nothing_and_fails() -> Res<()> {
    let (code, err, silent) = spec(&["agent-spawn-spec", "nope"])?;

    assert_eq!((code, err.is_empty(), silent), (1, false, true));

    Ok(())
}
