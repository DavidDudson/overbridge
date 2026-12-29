//! `go` and `next` against a fixture root and an open window: numbers follow the sidebar's order.

mod common;

use common::{Ran, Res, World, drive, world};
use ob_fs::gui_focus;
use pretty_assertions::assert_eq;

/// Run `words` with the window showing `shown`: the reply, and the workspace the window was asked to show.
fn run_shown(world: &World, shown: Option<&str>, words: &[&str]) -> Res<(Ran, Option<String>)> {
    let meta = world.root.join(".overbridge");
    gui_focus::show(&meta, shown)?;
    let words: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
    let ran = drive(world, None, &words, &[])?;

    Ok((ran, gui_focus::asked(&meta).map(|ask| ask.ws)))
}

fn go(world: &World, words: &[&str]) -> Res<(Ran, Option<String>)> {
    let mut all = vec!["go"];
    all.extend_from_slice(words);

    run_shown(world, None, &all)
}

#[test]
fn numbers_follow_the_sidebar_and_skip_an_iceboxed_workspace() -> Res<()> {
    let world = world("go")?;

    for (number, want) in [("1", "w1"), ("2", "w2"), ("3", "w3")] {
        let (ran, asked) = go(&world, &[number])?;

        assert_eq!(
            (ran.code, ran.out.as_str()),
            (0, format!("→ {want}").as_str()),
            "go {number}: {}",
            ran.err
        );
        assert_eq!(asked.as_deref(), Some(want));
    }
    let (past, _asked) = go(&world, &["4"])?;

    assert_eq!(
        (past.code, past.err.as_str()),
        (1, "overbridge: no workspace 4: 3 workspaces")
    );

    Ok(())
}

#[test]
fn a_workspace_being_removed_has_no_number_and_says_why() -> Res<()> {
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w1"]["removing"] =
        serde_json::json!({"since": "2026-01-01T00:00:00.000Z", "pid": std::process::id()});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let (first, _asked) = go(&world, &["1"])?;
    let (named, _asked) = go(&world, &["w1"])?;

    assert_eq!(first.out, "→ w2");
    assert_eq!(
        (named.code, named.err.as_str()),
        (1, "overbridge: no tab 'w1': w1 is being removed")
    );

    Ok(())
}

#[test]
fn review_environments_follow_the_main_list() -> Res<()> {
    let world = world("go")?;
    let file = world.root.join(".overbridge/state.json");
    let mut state: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    state["workspaces"]["w1"]["review"] = serde_json::json!({"pr": 1});
    std::fs::write(&file, serde_json::to_string(&state)?)?;

    let order: Vec<String> = ["1", "2", "3"]
        .iter()
        .map(|number| go(&world, &[number]).map(|(ran, _asked)| ran.out))
        .collect::<Res<_>>()?;

    assert_eq!(order, ["→ w2", "→ w3", "→ w1"]);

    Ok(())
}

#[test]
fn next_and_go_next_wrap_around_the_workspaces() -> Res<()> {
    let world = world("go")?;

    let (second, _asked) = run_shown(&world, Some("w1"), &["go", "next"])?;
    let (third, _asked) = run_shown(&world, Some("w2"), &["go", "next"])?;
    let (wrapped, asked) = run_shown(&world, Some("w3"), &["go", "next"])?;

    assert_eq!(
        (
            second.out.as_str(),
            third.out.as_str(),
            wrapped.out.as_str(),
            wrapped.err.as_str(),
            asked.as_deref()
        ),
        ("→ w2", "→ w3", "→ w1", "", Some("w1"))
    );

    Ok(())
}

#[test]
fn next_switches_to_the_waiting_tab_and_wraps_past_the_current_one() -> Res<()> {
    let world = world("go")?;
    let agent = world.root.join(".overbridge/agent");
    std::fs::create_dir_all(&agent)?;
    // a far-future time never goes stale
    for tab in ["w1", "w3"] {
        std::fs::write(
            agent.join(format!("{tab}.json")),
            r#"{"state":"waiting","at":4102444800000}"#,
        )?;
    }
    let (first, on_first) = run_shown(&world, None, &["next"])?;
    let (second, on_second) = run_shown(&world, Some("w1"), &["next"])?;
    let (third, on_third) = run_shown(&world, Some("w3"), &["next"])?;

    assert_eq!(
        (first.out.as_str(), on_first.as_deref(), first.err.as_str()),
        ("→ w1", Some("w1"), "")
    );
    assert_eq!(
        (second.out.as_str(), on_second.as_deref()),
        ("→ w3", Some("w3"))
    );
    assert_eq!(
        (third.out.as_str(), on_third.as_deref()),
        ("→ w1", Some("w1"))
    );

    Ok(())
}
