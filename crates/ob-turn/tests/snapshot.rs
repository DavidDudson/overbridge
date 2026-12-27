//! Against real repositories built with the `git` CLI.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

use ob_turn::diffcache::{MIN_CONTEXT, read_cached_diff};
use ob_turn::ring;
use ob_turn::snapshot::{
    Options, Seed, close_turn, read_start, record, turn_snapshot_path, workspace_repos,
    worktree_tree,
};
use pretty_assertions::assert_eq;

type Fallible<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn git(dir: &Path, args: &[&str]) -> Fallible<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.test",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_SYSTEM", "/dev/null")
        .output()?;

    if !out.status.success() {
        return Err(format!("git {args:?}: {}", String::from_utf8_lossy(&out.stderr)).into());
    }

    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn repo(dir: &Path) -> Fallible {
    fs::create_dir_all(dir)?;
    git(dir, &["init", "-q", "-b", "main"])?;

    Ok(())
}

fn put(dir: &Path, name: &str, text: &str) -> Fallible {
    let path = dir.join(name);

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, text)?;

    Ok(())
}

fn busy(dir: &Path) -> Fallible {
    repo(dir)?;
    put(dir, ".gitignore", "ignored.log\nbuild/\n")?;
    put(dir, "keep.txt", "keep\n")?;
    put(dir, "edit.txt", "one\ntwo\n")?;
    put(dir, "gone.txt", "bye\n")?;
    put(dir, "sub/deep.txt", "deep\n")?;
    git(dir, &["add", "-A"])?;
    git(dir, &["commit", "-q", "-m", "init"])?;
    put(dir, "edit.txt", "one\ntwo\nthree\n")?;
    fs::remove_file(dir.join("gone.txt"))?;
    put(dir, "new.txt", "untracked\n")?;
    put(dir, "ignored.log", "noise\n")?;
    put(dir, "build/out.bin", "noise\n")?;
    put(dir, "staged.txt", "staged\n")?;
    git(dir, &["add", "staged.txt"])?;
    put(dir, "staged.txt", "staged then edited\n")?;

    Ok(())
}

fn names(dir: &Path, tree: &str) -> Fallible<Vec<String>> {
    Ok(git(dir, &["ls-tree", "-r", "--name-only", tree])?
        .lines()
        .map(str::to_owned)
        .collect())
}

fn options(seed: Seed) -> Options {
    Options {
        seed,
        ..Options::default()
    }
}

#[test]
fn tree_holds_the_worktree_as_it_is_now() {
    let dir = tempfile::tempdir().unwrap();
    busy(dir.path()).unwrap();
    let status = git(dir.path(), &["status", "--porcelain"]).unwrap();

    for seed in [Seed::Head, Seed::Index] {
        let tree = worktree_tree(dir.path(), &options(seed)).expect("a tree");

        assert_eq!(
            names(dir.path(), &tree).unwrap(),
            [
                ".gitignore",
                "edit.txt",
                "keep.txt",
                "new.txt",
                "staged.txt",
                "sub/deep.txt"
            ],
            "files in the tree for {seed:?}"
        );
        assert_eq!(
            git(dir.path(), &["show", &format!("{tree}:edit.txt")]).unwrap(),
            "one\ntwo\nthree",
            "edited content for {seed:?}"
        );
        assert_eq!(
            git(dir.path(), &["show", &format!("{tree}:staged.txt")]).unwrap(),
            "staged then edited",
            "worktree wins over the staged copy for {seed:?}"
        );
    }

    assert_eq!(
        git(dir.path(), &["status", "--porcelain"]).unwrap(),
        status,
        "the repo's own index is untouched"
    );
}

#[test]
fn both_seeds_give_the_same_tree_id() {
    let dir = tempfile::tempdir().unwrap();
    busy(dir.path()).unwrap();

    assert_eq!(
        worktree_tree(dir.path(), &options(Seed::Index)).expect("an index tree"),
        worktree_tree(dir.path(), &options(Seed::Head)).expect("a head tree"),
        "tree id"
    );
}

#[test]
fn a_same_size_edit_made_as_the_index_was_written_is_in_the_tree() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path();
    repo(dir).unwrap();
    let then = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let stamp = |name: &str| {
        let file = fs::File::options()
            .write(true)
            .open(dir.join(name))
            .unwrap();
        file.set_modified(then).unwrap();
    };
    // ctime cannot be set, so take it out of the comparison.
    git(dir, &["config", "core.trustctime", "false"]).unwrap();
    put(dir, "racy.txt", "one\n").unwrap();
    stamp("racy.txt");
    git(dir, &["add", "racy.txt"]).unwrap();
    stamp(".git/index");
    put(dir, "racy.txt", "two\n").unwrap();
    stamp("racy.txt");

    let tree = worktree_tree(dir, &options(Seed::Index)).unwrap();

    assert_eq!(
        git(dir, &["show", &format!("{tree}:racy.txt")])
            .unwrap()
            .trim(),
        "two"
    );
}

#[test]
fn flagged_index_entries_still_show_their_edits() {
    for flag in [
        ["update-index", "--assume-unchanged", "edit.txt"],
        ["update-index", "--skip-worktree", "edit.txt"],
    ] {
        let dir = tempfile::tempdir().unwrap();
        busy(dir.path()).unwrap();
        git(dir.path(), &flag).unwrap();
        // A later edit to a flagged file leaves its index stat data stale.
        put(dir.path(), "edit.txt", "one\ntwo\nthree\nfour\n").unwrap();

        assert_eq!(
            worktree_tree(dir.path(), &options(Seed::Index)).expect("an index tree"),
            worktree_tree(dir.path(), &options(Seed::Head)).expect("a head tree"),
            "tree id with {flag:?}"
        );
    }
}

#[test]
fn a_repo_with_no_commit_still_has_a_tree() {
    let dir = tempfile::tempdir().unwrap();
    repo(dir.path()).unwrap();
    put(dir.path(), "a.txt", "a\n").unwrap();

    for seed in [Seed::Head, Seed::Index] {
        let tree = worktree_tree(dir.path(), &options(seed)).expect("a tree");

        assert_eq!(
            names(dir.path(), &tree).unwrap(),
            ["a.txt"],
            "files for {seed:?}"
        );
    }
}

#[test]
fn a_folder_that_is_not_a_repo_has_no_tree() {
    let dir = tempfile::tempdir().unwrap();

    assert_eq!(
        worktree_tree(&dir.path().join("missing"), &Options::default()),
        None,
        "missing folder"
    );
}

#[test]
fn repos_of_a_workspace_are_its_git_subfolders() {
    let ws = tempfile::tempdir().unwrap();

    repo(&ws.path().join("zeta")).unwrap();
    repo(&ws.path().join("alpha")).unwrap();
    repo(&ws.path().join(".hidden")).unwrap();
    fs::create_dir_all(ws.path().join("plain")).unwrap();
    put(ws.path(), "file.txt", "x").unwrap();
    put(ws.path(), "linked/.git", "gitdir: elsewhere\n").unwrap();

    assert_eq!(
        workspace_repos(ws.path()),
        ["alpha", "linked", "zeta"],
        "repos, sorted"
    );
}

#[test]
fn a_turn_is_snapshotted_then_closed_with_its_files_and_diff() {
    let root = tempfile::tempdir().unwrap();
    let (meta, ws_dir) = (root.path().join("meta"), root.path().join("ws"));
    busy(&ws_dir.join("app")).unwrap();
    let opts = Options::default();

    record(
        &meta,
        &ws_dir,
        "w",
        (1_000, Some("  first line  \nsecond")),
        &opts,
    )
    .unwrap();

    let (at, start) = read_start(&meta, "w").expect("a start");
    let ring = ring::read(&meta, "w");

    assert_eq!((at, start.len()), (1_000.0, 1), "snapshot file");
    assert_eq!(
        (ring.len(), ring[0].prompt.as_deref(), ring[0].end.is_none()),
        (1, Some("first line"), true),
        "an open turn"
    );

    put(
        &ws_dir.join("app"),
        "edit.txt",
        "one\ntwo\nthree\nfour\nfive\n",
    )
    .unwrap();
    put(&ws_dir.join("app"), "extra.txt", "a\nb\n").unwrap();
    put(&ws_dir.join("app"), "q\"x.txt", "a\n").unwrap();
    close_turn(&meta, &ws_dir, "w", &opts).unwrap();

    let ring = ring::read(&meta, "w");
    let turn = &ring[0];
    let files: Vec<_> = turn
        .files
        .as_ref()
        .expect("files")
        .iter()
        .map(|file| (file.path.as_str(), file.added, file.deleted))
        .collect();

    assert_eq!(
        files,
        [
            ("edit.txt", 2.0, 0.0),
            ("extra.txt", 2.0, 0.0),
            ("q\"x.txt", 1.0, 0.0)
        ],
        "changed files, biggest first (ties keep git order)"
    );
    assert!(turn.ended_at.is_some(), "the turn is stamped when it ended");

    let (base, target) = (&turn.start[0].1, &turn.end.as_ref().unwrap()[0].1);
    let cached = read_cached_diff(&meta, base, target, MIN_CONTEXT).expect("the diff is cached");

    assert_eq!(
        cached,
        git(
            &ws_dir.join("app"),
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "-M",
                "-U3",
                base,
                target,
                "--"
            ]
        )
        .unwrap()
            + "\n",
        "cached raw diff"
    );

    close_turn(&meta, &ws_dir, "w", &opts).unwrap();

    assert_eq!(
        ring::read(&meta, "w"),
        ring,
        "closing a closed turn changes nothing"
    );
}

/// Makes every `git add` in `dir` hang far past the close budget.
fn stall(dir: &Path) -> Fallible {
    git(dir, &["config", "filter.stall.clean", "sleep 5; cat"])?;
    put(dir, ".git/info/attributes", "* filter=stall\n")?;
    put(dir, "edit.txt", "changed\n")
}

#[test]
fn a_stalled_repo_leaves_the_whole_turn_for_the_next_prompt() {
    let root = tempfile::tempdir().unwrap();
    let (meta, ws_dir) = (root.path().join("meta"), root.path().join("ws"));
    busy(&ws_dir.join("app")).unwrap();
    busy(&ws_dir.join("lib")).unwrap();
    record(&meta, &ws_dir, "w", (1, None), &Options::default()).unwrap();
    stall(&ws_dir.join("lib")).unwrap();
    let opts = Options {
        close_budget: Duration::from_secs(1),
        ..Options::default()
    };

    let began = Instant::now();
    close_turn(&meta, &ws_dir, "w", &opts).unwrap();
    let held = began.elapsed();

    assert!(held < Duration::from_secs(4), "held {held:?}");
    assert!(
        ring::read(&meta, "w")[0].end.is_none(),
        "not closed with app alone"
    );
}

#[test]
fn an_interrupted_turn_ends_where_the_next_begins() {
    let root = tempfile::tempdir().unwrap();
    let (meta, ws_dir) = (root.path().join("meta"), root.path().join("ws"));
    busy(&ws_dir.join("app")).unwrap();
    let opts = Options::default();

    record(&meta, &ws_dir, "w", (1, None), &opts).unwrap();
    put(&ws_dir.join("app"), "later.txt", "x\n").unwrap();
    record(&meta, &ws_dir, "w", (2, Some("again")), &opts).unwrap();

    let ring = ring::read(&meta, "w");

    assert_eq!(ring.len(), 2, "two turns");
    assert_eq!(
        ring[0].end,
        Some(ring[1].start.clone()),
        "the first ended where the second began"
    );
    assert_ne!(
        ring[0].start, ring[1].start,
        "the later file changed the tree"
    );
}

#[test]
fn a_disabled_snapshot_drops_the_last_start_and_closes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (meta, ws_dir) = (root.path().join("meta"), root.path().join("ws"));
    busy(&ws_dir.join("app")).unwrap();

    record(&meta, &ws_dir, "w", (1, None), &Options::default()).unwrap();

    let off = Options {
        disabled: true,
        ..Options::default()
    };

    record(&meta, &ws_dir, "w", (2, None), &off).unwrap();
    close_turn(&meta, &ws_dir, "w", &off).unwrap();

    assert!(!turn_snapshot_path(&meta, "w").exists(), "no start file");
    assert_eq!(
        ring::read(&meta, "w").len(),
        1,
        "the ring is left as it was"
    );
}

#[test]
fn a_workspace_with_no_repo_records_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (meta, ws_dir) = (root.path().join("meta"), root.path().join("ws"));
    fs::create_dir_all(&ws_dir).unwrap();

    record(&meta, &ws_dir, "w", (1, None), &Options::default()).unwrap();

    assert_eq!(
        (read_start(&meta, "w"), ring::read(&meta, "w").len()),
        (None, 0),
        "nothing recorded"
    );
}
