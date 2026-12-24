//! `checkout` over a real bare clone, real worktrees and a scripted `gh` on `PATH`: what git ends up on, what the state claims, and
//! what a rival workspace or a bad word is refused with.

mod common;

use std::path::Path;
use std::process::Command;

use common::{Ran, Res, World, drive, world};
use ob_mux::exec::{Exec, Outcome};
use ob_mux::tmux::{Client, Options};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

/// A multiplexer with no session: every tmux call fails.
struct NoTmux;

impl Exec for NoTmux {
    fn run(&self, _cmd: &[String]) -> Outcome {
        Outcome::failure("")
    }
}

/// `words` run as workspace `bound` with the scripted `gh` first on `PATH`.
fn checkout(world: &World, bound: &str, words: &[&str]) -> Res<Ran> {
    let root = world.root.to_string_lossy().into_owned();
    let home = format!("{root}/home");
    let path = format!("{root}/bin:{}", std::env::var("PATH")?);
    let package = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()?;
    let package = package.to_string_lossy().into_owned();
    let env = [
        ("HOME", home.as_str()),
        ("XDG_CACHE_HOME", "/nonexistent"),
        ("OVERBRIDGE_HOOK_BIN", "/opt/ob-hook"),
        ("OVERBRIDGE_PACKAGE", package.as_str()),
        ("PATH", path.as_str()),
    ];
    let mux = Client::new(NoTmux, Options::default());
    let args: Vec<String> = std::iter::once("checkout")
        .chain(words.iter().copied())
        .map(str::to_owned)
        .collect();

    drive(world, Some(bound), &args, &mux, &env)
}

fn claim(world: &World, ws: &str) -> Res<Value> {
    let state: Value = serde_json::from_str(&std::fs::read_to_string(
        world.root.join(".overbridge/state.json"),
    )?)?;

    state
        .pointer(&format!("/workspaces/{ws}/repos/app"))
        .cloned()
        .ok_or_else(|| format!("{ws} claims no app").into())
}

fn head_of(world: &World, ws: &str) -> Res<String> {
    let shown = Command::new("git")
        .arg("-C")
        .arg(world.root.join(ws).join("app"))
        .args(["branch", "--show-current"])
        .output()?;

    Ok(String::from_utf8(shown.stdout)?.trim().to_owned())
}

fn commit_of(path: &Path, reference: &str) -> Res<String> {
    let shown = Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", reference])
        .output()?;

    Ok(String::from_utf8(shown.stdout)?.trim().to_owned())
}

#[test]
fn a_new_branch_is_cut_from_the_default_and_a_rival_is_refused_it() -> Res<()> {
    let world = world("checkout")?;
    let made = checkout(&world, "w2", &["app", "feat/new"])?;

    assert_eq!(
        (made.code, made.out.as_str(), made.err.as_str()),
        (0, "", "w2/app → feat/new")
    );
    assert_eq!(head_of(&world, "w2")?, "feat/new");
    assert_eq!(claim(&world, "w2")?, json!({"branch": "feat/new"}));
    assert_eq!(
        commit_of(&world.root.join("w2/app"), "HEAD")?,
        commit_of(&world.root.join(".bare/app.git"), "origin/main")?
    );

    let rival = checkout(&world, "w5", &["app", "feat/new"])?;

    assert_eq!(rival.code, 1);
    assert_eq!(
        rival.err,
        "adding app to w5\noverbridge: app feat/new (or its stack or issue) is claimed by workspace w2"
    );
    assert_eq!(head_of(&world, "w5")?, "");

    Ok(())
}

#[test]
fn a_remote_branch_is_tracked_and_an_existing_claim_is_replaced() -> Res<()> {
    let world = world("checkout")?;

    assert_eq!(checkout(&world, "w1", &["feat/remote"])?.code, 0);
    assert_eq!(head_of(&world, "w1")?, "feat/remote");
    assert_eq!(claim(&world, "w1")?, json!({"branch": "feat/remote"}));
    let upstream = Command::new("git")
        .arg("-C")
        .arg(world.root.join("w1/app"))
        .args([
            "for-each-ref",
            "--format=%(upstream:short)",
            "refs/heads/feat/remote",
        ])
        .output()?;

    assert_eq!(
        String::from_utf8(upstream.stdout)?.trim(),
        "origin/feat/remote"
    );

    Ok(())
}

#[test]
fn words_that_name_no_branch_change_nothing() -> Res<()> {
    let world = world("checkout")?;
    let before = std::fs::read_to_string(world.root.join(".overbridge/state.json"))?;

    for (bound, words, want) in [
        (
            "w2",
            &[][..],
            "usage: overbridge checkout <repo> <branch|#pr>",
        ),
        (
            "w2",
            &["app", "bad..name"],
            "invalid branch name 'bad..name'",
        ),
        (
            "w2",
            &["nope", "feat/x"],
            "unknown repo 'nope'. Register it with `overbridge repo add nope <url>`",
        ),
    ] {
        let refused = checkout(&world, bound, words)?;

        assert_eq!(
            (refused.code, refused.err),
            (1, format!("overbridge: {want}"))
        );
    }
    assert_eq!(
        std::fs::read_to_string(world.root.join(".overbridge/state.json"))?,
        before
    );
    assert_eq!(head_of(&world, "w2")?, "");

    Ok(())
}

#[test]
fn a_pr_is_looked_up_with_gh_and_a_fork_pr_is_fetched_under_a_local_name() -> Res<()> {
    let world = world("checkout")?;
    let same = checkout(&world, "w2", &["app", "#5"])?;

    assert_eq!(
        (same.code, same.err.as_str()),
        (0, "w2/app → feat/five (PR #5)")
    );
    assert_eq!(head_of(&world, "w2")?, "feat/five");
    assert_eq!(
        claim(&world, "w2")?,
        json!({"branch": "feat/five", "pr": 5})
    );

    let fork = checkout(&world, "w2", &["app", "#6"])?;

    assert_eq!((fork.code, fork.err.as_str()), (0, "w2/app → pr-6 (PR #6)"));
    assert_eq!(head_of(&world, "w2")?, "pr-6");
    assert_eq!(
        commit_of(&world.root.join("w2/app"), "HEAD")?,
        commit_of(&world.root.join("w2/app"), "refs/remotes/origin/pr/6")?
    );

    let unknown = checkout(&world, "w2", &["app", "#99"])?;

    assert_eq!(unknown.code, 1);
    assert!(
        unknown.err.contains("no pull requests found"),
        "{}",
        unknown.err
    );

    Ok(())
}

#[test]
fn a_pr_in_a_stack_pulls_every_layer_and_holds_them_all() -> Res<()> {
    let world = world("checkout")?;
    let pulled = checkout(&world, "w2", &["app", "#7"])?;

    assert_eq!(pulled.code, 0, "{}", pulled.err);
    assert_eq!(
        pulled.err,
        "w2/app → feat/layer-b (PR #7)\nstack: (main) <- feat/layer-a <- feat/layer-b"
    );
    assert_eq!(head_of(&world, "w2")?, "feat/layer-b");

    let rival = checkout(&world, "w1", &["app", "feat/layer-a"])?;

    assert_eq!(rival.code, 1);
    assert_eq!(
        rival.err,
        "overbridge: app feat/layer-a (or its stack or issue) is claimed by workspace w2"
    );

    Ok(())
}
