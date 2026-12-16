//! `scratch-tree` over a real bare clone: what it makes, lists and removes, what it refuses, and what it audits.

mod common;

use std::path::{Path, PathBuf};

use common::{World, audits, drive, git, world};
use pretty_assertions::assert_eq;

fn bare(world: &World) -> PathBuf {
    world.root.join(".bare/app.git")
}

fn scratch(world: &World, ws: &str) -> PathBuf {
    world.root.join(".overbridge/tmp").join(ws).join("scratch")
}

fn tree(world: &World, ws: &str) -> PathBuf {
    world.root.join(ws).join("app")
}

/// `scratch-tree <words>` as the agent of `ws`.
fn tool(world: &World, ws: &str, words: &[&str]) -> common::Ran {
    let mut all = vec!["scratch-tree"];

    all.extend(words);

    drive(world, Some(ws), &tree(world, ws), &all)
}

fn made(world: &World, ws: &str) -> PathBuf {
    let ran = tool(world, ws, &["app", "main"]);

    assert_eq!(ran.code, 0, "{}", ran.err);

    PathBuf::from(ran.out)
}

#[test]
fn a_detached_worktree_lands_in_the_workspace_scratch_folder() {
    let world = world();
    let path = made(&world, "u1");

    assert!(path.starts_with(scratch(&world, "u1")));
    assert_eq!(
        git(&path, &["rev-parse", "HEAD"]),
        git(&bare(&world), &["rev-parse", "main"])
    );
    assert_eq!(git(&path, &["branch", "--show-current"]), "");
    assert!(git(&bare(&world), &["worktree", "list"]).contains(path.to_str().unwrap()));
    assert_eq!(tool(&world, "u1", &["ls"]).out, path.display().to_string());

    let record = audits(&world, "u1").pop().unwrap();

    assert_eq!(
        (record["action"].as_str(), record["ok"].as_bool()),
        (Some("scratch-tree"), Some(true))
    );
}

#[test]
fn a_bad_rev_or_repo_is_refused_and_audited() {
    let world = world();

    for rev in ["--help", "main..HEAD", "nope-not-a-rev", "-x"] {
        assert_eq!(tool(&world, "u1", &["app", rev]).code, 1, "{rev}");
    }
    let other = tool(&world, "u1", &["other", "main"]);

    assert_eq!(other.err, "overbridge: other is not a repo of u1");
    assert_eq!(
        audits(&world, "u1").pop().unwrap()["detail"].as_str(),
        Some("other is not a repo of u1")
    );
    assert!(!scratch(&world, "u1").exists());
}

#[test]
fn rm_takes_only_a_tree_directly_under_this_workspace_scratch_folder() {
    let world = world();
    let path = made(&world, "u1");
    let (home, parent) = (tree(&world, "u1"), path.join(".."));

    for given in [home.to_str().unwrap(), parent.to_str().unwrap()] {
        let ran = tool(&world, "u1", &["rm", given]);

        assert_eq!(ran.code, 1, "{given}");
        assert!(
            ran.err
                .contains("not one of this workspace's scratch trees"),
            "{}",
            ran.err
        );
    }
    assert_eq!(tool(&world, "u2", &["rm", path.to_str().unwrap()]).code, 1);
    assert!(path.exists());

    let removed = tool(&world, "u1", &["rm", path.to_str().unwrap()]);

    assert_eq!(
        (removed.code, removed.out),
        (0, format!("removed {}", path.display()))
    );
    assert!(!path.exists());
    assert!(!git(&bare(&world), &["worktree", "list"]).contains(path.to_str().unwrap()));
}

#[test]
fn a_workspace_holds_five_trees_at_most() {
    let world = world();
    let paths: std::collections::BTreeSet<PathBuf> = (0..5).map(|_| made(&world, "u2")).collect();
    let over = tool(&world, "u2", &["app", "main"]);

    assert_eq!(paths.len(), 5);
    assert_eq!(over.code, 1);
    assert!(over.err.contains("scratch trees exist"), "{}", over.err);
}

#[test]
fn a_symlink_cannot_point_rm_elsewhere() {
    let world = world();
    let real = made(&world, "u1");
    let link = scratch(&world, "u1").join("link");

    std::os::unix::fs::symlink(tree(&world, "u2"), &link).unwrap();

    assert_eq!(tool(&world, "u1", &["rm", link.to_str().unwrap()]).code, 1);
    assert!(tree(&world, "u2").exists());
    std::fs::remove_file(&link).unwrap();
    assert_eq!(tool(&world, "u1", &["rm", real.to_str().unwrap()]).code, 0);
}

#[test]
fn a_symlinked_scratch_folder_is_never_trusted() {
    let world = world();
    let victim = made(&world, "u1");
    let folder = scratch(&world, "u1");
    let moved = world.dir.path().join("moved-scratch");

    std::fs::rename(&folder, &moved).unwrap();
    std::os::unix::fs::symlink(world.root.join("u1"), &folder).unwrap();

    assert!(
        tool(&world, "u1", &["app", "main"])
            .err
            .contains("not a plain folder")
    );
    assert_eq!(tool(&world, "u1", &["ls"]).out, "");
    assert_eq!(
        tool(&world, "u1", &["rm", tree(&world, "u1").to_str().unwrap()]).code,
        1
    );
    assert!(tree(&world, "u1").exists());

    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&moved, &folder).unwrap();
    assert_eq!(
        tool(&world, "u1", &["rm", victim.to_str().unwrap()]).code,
        0
    );
}

#[test]
fn usage_and_unbound_runs_are_worded_here() {
    let world = world();
    let table: [(&[&str], &str); 3] = [
        (
            &[],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
        (
            &["a", "b", "c"],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
        (
            &["rm"],
            "overbridge: usage: overbridge scratch-tree <repo> <rev> | ls | rm <path>",
        ),
    ];

    for (words, wanted) in table {
        assert_eq!(tool(&world, "u1", words).err, wanted, "{words:?}");
    }
    let unbound = drive(&world, None, Path::new("."), &["scratch-tree", "ls"]);

    assert_eq!(
        (unbound.code, unbound.err.as_str()),
        (
            1,
            "overbridge: not inside a workspace; cd into one or pass --ws <name>"
        )
    );
}
