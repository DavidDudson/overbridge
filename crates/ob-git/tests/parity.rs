//! Each read runs against fixture repos on the CLI backend and on gix, and both must give the same literal answer.

mod support;

use std::path::Path;

use ob_git::{Backends, CHANGED_MAX, CliGit, Git, GitRead as _, GixGit};
use pretty_assertions::assert_eq;
use support::Fixture;

fn backends() -> [(&'static str, Git); 2] {
    [
        ("cli", Git::new(Backends::ALL_CLI, CliGit::default())),
        ("gix", Git::new(Backends::ALL_GIX, CliGit::default())),
    ]
}

#[test]
fn clean_clone_on_main() {
    let f = Fixture::new();
    let sha = f.sha();

    for (name, g) in backends() {
        assert_eq!(
            g.current_branch(&f.wt).as_deref(),
            Some("main"),
            "{name} branch"
        );
        assert_eq!(g.head(&f.wt), "main", "{name} head");
        assert_eq!(
            g.head_sha(&f.wt).as_deref(),
            Some(sha.as_str()),
            "{name} sha"
        );
        assert_eq!(
            g.head_time_ms(&f.wt),
            Some(1_704_164_645_000),
            "{name} time"
        );
        assert!(!g.is_dirty(&f.wt), "{name} dirty");
        assert_eq!(
            g.changed_files(&f.wt, CHANGED_MAX),
            Vec::<String>::new(),
            "{name} changed"
        );
        assert!(!g.has_unpushed(&f.wt), "{name} unpushed");
        assert!(!g.has_stash(&f.wt, &[]), "{name} stash");
        assert_eq!(g.commits_past(&f.wt, "origin/main"), Some(0), "{name} past");
        assert_eq!(
            g.merge_base(&f.wt, "HEAD", "origin/main").as_deref(),
            Some(sha.as_str()),
            "{name} base"
        );
    }
}

#[test]
fn local_commits_are_unpushed_and_past_the_remote() {
    let f = Fixture::new();
    let pushed = f.sha();
    f.write("b.txt", "two\n");
    f.commit("second");
    f.write("c.txt", "three\n");
    f.commit("third");

    for (name, g) in backends() {
        assert!(g.has_unpushed(&f.wt), "{name} unpushed");
        assert_eq!(g.commits_past(&f.wt, "origin/main"), Some(2), "{name} past");
        assert_eq!(
            g.commits_past(&f.wt, "nope"),
            None,
            "{name} past unknown ref"
        );
        assert_eq!(
            g.merge_base(&f.wt, "HEAD", "origin/main").as_deref(),
            Some(pushed.as_str()),
            "{name} base"
        );
    }
}

#[test]
fn dirty_tree_lists_status_lines() {
    let f = Fixture::new();
    f.write("a.txt", "changed\n");
    f.write("new file.txt", "x\n");

    for (name, g) in backends() {
        assert!(g.is_dirty(&f.wt), "{name} dirty");
        assert_eq!(
            g.changed_files(&f.wt, CHANGED_MAX),
            [" M a.txt", "?? new file.txt"],
            "{name} changed"
        );
        assert_eq!(g.changed_files(&f.wt, 1), [" M a.txt"], "{name} cap");
    }
}

#[test]
fn a_rename_is_one_entry_without_its_source() {
    let f = Fixture::new();
    f.git(&["mv", "a.txt", "b.txt"]);
    f.write("z.txt", "x\n");

    for (name, g) in backends() {
        assert_eq!(
            g.changed_files(&f.wt, CHANGED_MAX),
            ["R  b.txt", "?? z.txt"],
            "{name} changed"
        );
    }
}

#[test]
fn detached_head_has_no_branch() {
    let f = Fixture::new();
    let short = f.git(&["rev-parse", "--short", "HEAD"]);
    f.git(&["checkout", "--quiet", "--detach"]);

    for (name, g) in backends() {
        assert_eq!(g.current_branch(&f.wt), None, "{name} branch");
        assert_eq!(g.head(&f.wt), format!("detached@{short}"), "{name} head");
    }
}

#[test]
fn a_stash_counts_only_for_its_branch() {
    let f = Fixture::new();
    f.git(&["checkout", "--quiet", "-b", "mainline"]);
    f.write("a.txt", "wip\n");
    f.git(&["stash", "push", "--quiet"]);
    f.git(&["checkout", "--quiet", "-b", "feature"]);

    for (name, g) in backends() {
        assert!(!g.has_stash(&f.wt, &[]), "{name} other branch");
        assert!(
            g.has_stash(&f.wt, &[Some("mainline")]),
            "{name} named branch"
        );
        assert!(
            !g.has_stash(&f.wt, &[Some("main"), None]),
            "{name} a branch name that prefixes the stash's is not a match"
        );
    }
}

#[test]
fn contained_in_pr_head_is_ancestry() {
    let f = Fixture::new();
    let base = f.sha();
    f.write("b.txt", "two\n");
    let tip = f.commit("second");
    f.git(&["reset", "--quiet", "--hard", &base]);

    for (name, g) in backends() {
        assert!(
            g.contained_in_pr_head(&f.wt, &tip),
            "{name} HEAD is an ancestor of the PR head"
        );
        assert!(
            g.contained_in_pr_head(&f.wt, &base),
            "{name} HEAD is the PR head"
        );
    }
    f.git(&["reset", "--quiet", "--hard", &tip]);
    f.write("c.txt", "three\n");
    f.commit("third");

    for (name, g) in backends() {
        assert!(
            !g.contained_in_pr_head(&f.wt, &tip),
            "{name} a commit past the PR head is unsaved"
        );
        assert!(
            !g.contained_in_pr_head(&f.wt, &"0".repeat(40)),
            "{name} unknown object that cannot be fetched"
        );
    }
}

#[test]
fn a_missing_worktree_gets_neutral_answers() {
    let gone = Path::new("/nonexistent/ob-git-test");

    for (name, g) in backends() {
        assert_eq!(g.head(gone), "(missing)", "{name}");
        assert_eq!(g.current_branch(gone), None, "{name}");
        assert_eq!(g.head_sha(gone), None, "{name}");
        assert!(!g.is_dirty(gone), "{name}");
        assert!(!g.has_unpushed(gone), "{name}");
        assert!(!g.has_stash(gone, &[]), "{name}");
        assert!(g.contained_in_pr_head(gone, "abc"), "{name}");
        assert_eq!(g.commits_past(gone, "origin/main"), None, "{name}");
    }
}

#[test]
fn a_worktree_linked_to_a_bare_repo_reads_like_a_clone() {
    let f = Fixture::new();
    let linked = f.wt.with_file_name("linked");
    support::git(
        &f.origin,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feat",
            linked.to_str().expect("utf8"),
            "main",
        ],
    );
    std::fs::write(linked.join("n.txt"), "n\n").expect("write");
    support::git(&linked, &["add", "-A"]);
    support::git(&linked, &["commit", "--quiet", "-m", "linked"]);

    for (name, g) in backends() {
        assert_eq!(
            g.current_branch(&linked).as_deref(),
            Some("feat"),
            "{name} branch"
        );
        assert_eq!(g.commits_past(&linked, "main"), Some(1), "{name} past");
        assert!(g.has_unpushed(&linked), "{name} unpushed");
    }
}

#[test]
fn gix_answers_without_falling_back_to_the_cli() {
    let f = Fixture::new();
    f.write("b.txt", "two\n");
    f.commit("second");
    let gix = GixGit;

    assert_eq!(gix.current_branch(&f.wt), Some(Some("main".to_owned())));
    assert_eq!(gix.head_sha(&f.wt), Some(f.sha()));
    assert_eq!(gix.head_time_ms(&f.wt), Some(1_704_164_645_000));
    assert_eq!(gix.has_unpushed(&f.wt), Some(true));
    assert_eq!(gix.commits_past(&f.wt, "origin/main"), Some(1));
    assert_eq!(gix.has_stash(&f.wt, &["main"]), Some(false));
    assert_eq!(gix.contained_in_pr_head(&f.wt, "origin/main"), Some(false));
    assert_eq!(gix.merge_base(&f.wt, "HEAD", "origin/main").is_some(), true);
}
