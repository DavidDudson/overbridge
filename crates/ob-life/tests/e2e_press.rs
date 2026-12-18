//! `top press` queues one `<ms> <key>` line per press in `<meta>/top-press/<tab>`, which the panel of that tab drains.
//!
//! The multiplexer is the process boundary: a fake that names the focused tab.

mod common;

use common::{Res, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// A tmux whose `display-message` names tab `focused`.
struct Focused;

impl Exec for Focused {
    fn run(&self, cmd: &[String]) -> Outcome {
        if cmd.iter().any(|word| word == "display-message") {
            Outcome::success("focused\n")
        } else {
            Outcome::failure("")
        }
    }
}

fn words(line: &[&str]) -> Vec<String> {
    line.iter().map(|word| (*word).to_owned()).collect()
}

fn queue(world: &common::World, tab: &str) -> Res<Vec<(u64, String)>> {
    let text = std::fs::read_to_string(world.root.join(".overbridge/top-press").join(tab))?;

    text.lines()
        .map(|line| {
            let (at, key) = line.split_once(' ').ok_or("a `<ms> <key>` line")?;

            Ok((at.parse()?, key.to_owned()))
        })
        .collect()
}

#[test]
fn presses_append_in_order_to_the_tab_they_name() -> Res<()> {
    let world = world("press")?;
    let mux = Client::new(Focused, Options::default());

    for line in [
        &["top", "press", "m", "--ws", "tab-a"][..],
        &["top", "press", "1", "--ws", "tab-a"],
        &["top", "press", "i", "--ws", "tab-b"],
    ] {
        assert_eq!(
            drive(&world, None, &words(line), &mux, &[])?.code,
            0,
            "{line:?}"
        );
    }
    let keys = |tab: &str| -> Res<Vec<String>> {
        Ok(queue(&world, tab)?
            .into_iter()
            .map(|(_at, key)| key)
            .collect())
    };

    assert_eq!(keys("tab-a")?, ["m", "1"]);
    assert_eq!(keys("tab-b")?, ["i"]);

    Ok(())
}

#[test]
fn the_tab_is_the_multiplexers_focused_one_without_ws() -> Res<()> {
    let world = world("press")?;
    let mux = Client::new(Focused, Options::default());
    let ran = drive(&world, None, &words(&["top", "press", "D"]), &mux, &[])?;

    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(ran.out, "", "a press prints nothing");
    assert_eq!(
        queue(&world, "focused")?
            .into_iter()
            .map(|(_at, key)| key)
            .collect::<Vec<_>>(),
        ["D"]
    );

    Ok(())
}
