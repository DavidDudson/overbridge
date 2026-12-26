//! `checkout` over real git worktrees and a fake `gh`: what a failed stack pull leaves behind.

mod common;

use std::process::Command;

use common::{Res, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;

/// `checkout` never touches tmux.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

#[test]
fn a_failed_stack_pull_leaves_a_fresh_worktree_detached() -> Res<()> {
    let world = world("checkoutstackfails")?;
    let path = format!(
        "{}:{}",
        world.root.join("bin").display(),
        std::env::var("PATH")?
    );
    let words = ["checkout", "app", "#7"].map(str::to_owned);

    let ran = drive(
        &world,
        Some("w5"),
        &words,
        &Client::new(NoTmux, Options::default()),
        &[("PATH", &path)],
    )?;
    let branch = Command::new("git")
        .arg("-C")
        .arg(world.root.join("w5/app"))
        .args(["branch", "--show-current"])
        .output()?;

    assert_eq!((ran.code, ran.out.as_str()), (1, ""), "{}", ran.err);
    assert!(ran.err.contains("stack refused"), "{}", ran.err);
    assert_eq!(String::from_utf8(branch.stdout)?, "");

    Ok(())
}
