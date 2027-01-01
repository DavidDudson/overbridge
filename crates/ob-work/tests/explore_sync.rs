//! `explore sync <repo>` over a real source repo, bare clone and `<root>/@explore` checkout: its moves and stderr
//! notes.

mod common;

use ob_provider_github_actions_run::CI;
use std::path::{Path, PathBuf};

use common::{Res, World, git, world};
use ob_cli::Env;
use ob_work::{Exit, Io, run};
use pretty_assertions::assert_eq;

/// The bots the binaries link.
const BOTS: ob_prlist::Bots = ob_prlist::Bots(&[
    ob_provider_copilot_run::BOT,
    ob_provider_coderabbit_run::BOT,
]);

/// The world, with the bare clone set up as `repo add` leaves it (remote-tracking refs), and the source repo's path.
fn explore_world() -> Res<(World, PathBuf)> {
    let world = world()?;
    let src = world.root.parent().ok_or("no parent")?.join("src");
    let bare = world.root.join(".bare/app.git");

    git(
        &bare,
        &[
            "config",
            "remote.origin.fetch",
            "+refs/heads/*:refs/remotes/origin/*",
        ],
    )?;
    git(&bare, &["fetch", "origin", "--prune", "--quiet"])?;

    Ok((world, src))
}

/// `explore sync <repo>`: the exit code and what it wrote to stderr.
fn sync(world: &World, repo: &str) -> Res<(i32, String)> {
    let env = Env {
        root: world.root.clone(),
        cwd: world.root.clone(),
        name: None,
        vocabulary: ob_provider_all::PROVIDERS.vocabulary(),
    };
    let words: Vec<String> = ["explore", "sync", repo].map(str::to_owned).to_vec();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let exit = run(
        (&env, BOTS),
        &words,
        (
            ob_provider::registry![],
            CI.runs,
            ob_provider_github_run::FORGE,
            &[],
        ),
        &mut Io {
            now_ms: 0,
            out: &mut out,
            err: &mut err,
        },
    );
    let Exit::Code(code) = exit else {
        return Err("it fell back".into());
    };

    Ok((code, String::from_utf8(err)?))
}

fn checkout(world: &World) -> PathBuf {
    world.root.join("@explore/app")
}

fn head(dir: &Path) -> Res<String> {
    git(dir, &["rev-parse", "HEAD"])
}

fn commit_in_source(src: &Path, message: &str) -> Res<String> {
    git(src, &["commit", "-q", "--allow-empty", "-m", message])?;

    head(src)
}

#[test]
fn a_missing_checkout_is_added_at_the_tip() -> Res<()> {
    let (world, src) = explore_world()?;

    assert_eq!(sync(&world, "app")?, (0, String::new()));
    assert_eq!(head(&checkout(&world))?, head(&src)?);
    Ok(())
}

#[test]
fn a_clean_checkout_follows_the_tip() -> Res<()> {
    let (world, src) = explore_world()?;

    sync(&world, "app")?;
    let tip = commit_in_source(&src, "two")?;

    assert_eq!(sync(&world, "app")?, (0, String::new()));
    assert_eq!(head(&checkout(&world))?, tip);
    Ok(())
}

#[test]
fn local_edits_and_commits_are_left_alone_with_a_note() -> Res<()> {
    let (world, src) = explore_world()?;
    let dir = checkout(&world);

    std::fs::write(src.join("a.txt"), "one\n")?;
    git(&src, &["add", "a.txt"])?;
    commit_in_source(&src, "file")?;
    sync(&world, "app")?;
    std::fs::write(dir.join("a.txt"), "edited\n")?;

    assert_eq!(
        sync(&world, "app")?,
        (0, "app has local changes. Left it where it is\n".to_owned())
    );

    git(&dir, &["checkout", "--quiet", "--", "a.txt"])?;
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "mine"])?;
    let mine = head(&dir)?;

    assert_eq!(
        sync(&world, "app")?,
        (
            0,
            "app has commits not on origin/main. Left it where it is\n".to_owned()
        )
    );
    assert_eq!(head(&dir)?, mine);
    Ok(())
}

#[test]
fn an_untracked_file_does_not_hold_the_checkout_back() -> Res<()> {
    let (world, src) = explore_world()?;

    sync(&world, "app")?;
    std::fs::write(checkout(&world).join("stray.txt"), "x\n")?;
    let tip = commit_in_source(&src, "two")?;

    assert_eq!(sync(&world, "app")?, (0, String::new()));
    assert_eq!(head(&checkout(&world))?, tip);
    Ok(())
}

#[test]
fn an_unregistered_repo_says_how_to_register_it() -> Res<()> {
    let (world, _src) = explore_world()?;

    assert_eq!(
        sync(&world, "nope")?,
        (
            1,
            "overbridge: unknown repo 'nope'. Register it with `overbridge repo add nope <url>`\n"
                .to_owned()
        )
    );
    Ok(())
}
