//! Each read runs against fixture repos on the CLI backend and on gix, and both must give the same literal answer.

use std::io;
use std::path::Path;
use std::time::Duration;

use crate::support::{Fixture, git};
use ob_git::{Backends, CHANGED_MAX, CliGit, Git, GitRead as _, GixGit};
use pretty_assertions::assert_eq;

fn backends() -> [(&'static str, Git); 2] {
    [
        ("cli", Git::new(Backends::ALL_CLI, CliGit::default())),
        ("gix", Git::new(Backends::ALL_GIX, CliGit::default())),
    ]
}

fn assert_head(name: &str, backend: &Git, fixture: &Fixture, sha: &str) {
    assert_eq!(
        backend.current_branch(fixture.wt()).as_deref(),
        Some("main"),
        "{name} branch"
    );
    assert_eq!(backend.head(fixture.wt()), "main", "{name} head");
    assert_eq!(
        backend.head_sha(fixture.wt()).as_deref(),
        Some(sha),
        "{name} sha"
    );
    assert_eq!(
        backend.head_time_ms(fixture.wt()),
        Some(1_704_164_645_000),
        "{name} time"
    );
}

fn assert_clean_tree(name: &str, backend: &Git, fixture: &Fixture) {
    assert!(!backend.is_dirty(fixture.wt()), "{name} dirty");
    assert_eq!(
        backend.changed_files(fixture.wt(), CHANGED_MAX),
        Vec::<String>::new(),
        "{name} changed"
    );
    assert!(!backend.has_unpushed(fixture.wt()), "{name} unpushed");
    assert!(!backend.has_stash(fixture.wt(), &[]), "{name} stash");
}

fn assert_in_sync(name: &str, backend: &Git, fixture: &Fixture, sha: &str) {
    assert_eq!(
        backend.commits_past(fixture.wt(), "origin/main"),
        Some(0),
        "{name} past"
    );
    assert_eq!(
        backend
            .merge_base(fixture.wt(), "HEAD", "origin/main")
            .as_deref(),
        Some(sha),
        "{name} base"
    );
}

#[test]
fn clean_clone_on_main() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let sha = fixture.sha()?;

    for (name, backend) in backends() {
        assert_head(name, &backend, &fixture, &sha);
        assert_clean_tree(name, &backend, &fixture);
        assert_in_sync(name, &backend, &fixture, &sha);
    }

    Ok(())
}

#[test]
fn local_commits_are_unpushed_and_past_the_remote() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let pushed = fixture.sha()?;
    fixture.write("b.txt", "two\n")?;
    fixture.commit("second")?;
    fixture.write("c.txt", "three\n")?;
    fixture.commit("third")?;

    for (name, backend) in backends() {
        assert!(backend.has_unpushed(fixture.wt()), "{name} unpushed");
        assert_eq!(
            backend.commits_past(fixture.wt(), "origin/main"),
            Some(2),
            "{name} past"
        );
        assert_eq!(
            backend.commits_past(fixture.wt(), "nope"),
            None,
            "{name} past unknown ref"
        );
        assert_eq!(
            backend
                .merge_base(fixture.wt(), "HEAD", "origin/main")
                .as_deref(),
            Some(pushed.as_str()),
            "{name} base"
        );
    }

    Ok(())
}

#[test]
fn dirty_tree_lists_status_lines() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write("a.txt", "changed\n")?;
    fixture.write("new file.txt", "x\n")?;

    for (name, backend) in backends() {
        assert!(backend.is_dirty(fixture.wt()), "{name} dirty");
        assert_eq!(
            backend.changed_files(fixture.wt(), CHANGED_MAX),
            [" M a.txt", "?? new file.txt"],
            "{name} changed"
        );
        assert_eq!(
            backend.changed_files(fixture.wt(), 1),
            [" M a.txt"],
            "{name} cap"
        );
    }

    Ok(())
}

#[test]
fn a_rename_is_one_entry_without_its_source() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["mv", "a.txt", "b.txt"])?;
    fixture.write("z.txt", "x\n")?;

    for (name, backend) in backends() {
        assert_eq!(
            backend.changed_files(fixture.wt(), CHANGED_MAX),
            ["R  b.txt", "?? z.txt"],
            "{name} changed"
        );
    }

    Ok(())
}

#[test]
fn detached_head_has_no_branch() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let short = fixture.git(&["rev-parse", "--short", "HEAD"])?;
    fixture.git(&["checkout", "--quiet", "--detach"])?;

    for (name, backend) in backends() {
        assert_eq!(backend.current_branch(fixture.wt()), None, "{name} branch");
        assert_eq!(
            backend.head(fixture.wt()),
            format!("detached@{short}"),
            "{name} head"
        );
    }

    Ok(())
}

#[test]
fn a_stash_counts_only_for_its_branch() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["checkout", "--quiet", "-b", "mainline"])?;
    fixture.write("a.txt", "wip\n")?;
    fixture.git(&["stash", "push", "--quiet"])?;
    fixture.git(&["checkout", "--quiet", "-b", "feature"])?;

    for (name, backend) in backends() {
        assert!(!backend.has_stash(fixture.wt(), &[]), "{name} other branch");
        assert!(
            backend.has_stash(fixture.wt(), &[Some("mainline")]),
            "{name} named branch"
        );
        assert!(
            !backend.has_stash(fixture.wt(), &[Some("main"), None]),
            "{name} a branch name that prefixes the stash's is not a match"
        );
    }

    Ok(())
}

#[test]
fn contained_in_pr_head_is_ancestry() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let base = fixture.sha()?;
    fixture.write("b.txt", "two\n")?;
    let tip = fixture.commit("second")?;
    fixture.git(&["reset", "--quiet", "--hard", &base])?;

    for (name, backend) in backends() {
        assert!(
            backend.contained_in_pr_head(fixture.wt(), &tip),
            "{name} HEAD is an ancestor of the PR head"
        );
        assert!(
            backend.contained_in_pr_head(fixture.wt(), &base),
            "{name} HEAD is the PR head"
        );
    }
    fixture.git(&["reset", "--quiet", "--hard", &tip])?;
    fixture.write("c.txt", "three\n")?;
    fixture.commit("third")?;

    for (name, backend) in backends() {
        assert!(
            !backend.contained_in_pr_head(fixture.wt(), &tip),
            "{name} a commit past the PR head is unsaved"
        );
        assert!(
            !backend.contained_in_pr_head(fixture.wt(), &"0".repeat(40)),
            "{name} unknown object that cannot be fetched"
        );
    }

    Ok(())
}

/// A PR of one commit, squashed away: `main` moves on, and the PR head is that commit rebased onto it.
#[test]
fn only_a_commit_the_pr_head_and_main_lack_is_left_over() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["remote", "set-head", "origin", "main"])?;
    fixture.git(&["checkout", "--quiet", "-b", "feat"])?;
    fixture.write("b.txt", "two\n")?;
    let old = fixture.commit("feature")?;
    fixture.git(&["checkout", "--quiet", "main"])?;
    fixture.write("c.txt", "three\n")?;
    fixture.commit("main moves")?;
    fixture.git(&["push", "--quiet", "origin", "main"])?;
    fixture.git(&["checkout", "--quiet", "-b", "rebased"])?;
    fixture.git(&["cherry-pick", &old])?;
    let pr_head = fixture.sha()?;

    for (name, backend) in backends() {
        fixture.git(&["checkout", "--quiet", "--detach", &old])?;
        assert!(
            backend.contained_in_pr_head(fixture.wt(), &pr_head),
            "{name} a pre-rebase copy adds nothing"
        );
        fixture.git(&["merge", "--quiet", "--no-ff", "-m", "merge main", "main"])?;
        assert!(
            backend.contained_in_pr_head(fixture.wt(), &pr_head),
            "{name} a clean merge of main adds nothing"
        );
        fixture.write("d.txt", "four\n")?;
        fixture.commit("after the merge")?;
        assert!(
            !backend.contained_in_pr_head(fixture.wt(), &pr_head),
            "{name} new work is left over"
        );
        let names: Vec<String> = backend
            .leftover_commits(fixture.wt(), &pr_head)
            .into_iter()
            .flatten()
            .filter_map(|line| line.split_once(' ').map(|(_, subject)| subject.to_owned()))
            .collect();
        assert_eq!(names, vec!["after the merge".to_owned()], "{name}");
    }

    fixture.git(&["checkout", "--quiet", "--detach", "main"])?;
    fixture.write("e.txt", "five\n")?;
    let elsewhere = fixture.commit("only main has it")?;
    fixture.git(&["push", "--quiet", "origin", "HEAD:main"])?;
    fixture.git(&["revert", "--no-edit", &elsewhere])?;
    fixture.git(&["push", "--quiet", "origin", "HEAD:main"])?;
    fixture.git(&["cherry-pick", &elsewhere])?;
    assert!(
        !CliGit::default().contained_in_pr_head(fixture.wt(), &pr_head),
        "work main took and reverted is not saved there"
    );

    fixture.git(&["checkout", "--quiet", "--detach", &old])?;
    fixture.git(&["merge", "--quiet", "--no-ff", "--no-commit", "main"])?;
    fixture.write("c.txt", "edited in the merge\n")?;
    fixture.commit("evil merge")?;
    assert!(
        !CliGit::default()
            .leftover_commits(fixture.wt(), &pr_head)
            .is_some_and(|left| left.is_empty()),
        "a merge with a hand-made change is work"
    );

    Ok(())
}

/// A lower stack layer lands as one squash commit, and the next layer's PR head is rebased onto it.
#[test]
fn commits_the_pr_head_holds_squashed_together_are_not_left_over() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["checkout", "--quiet", "-b", "feat"])?;
    fixture.write("b.txt", "one\n")?;
    fixture.commit("lower, first")?;
    fixture.write("b.txt", "two\n")?;
    let old = fixture.commit("lower, second")?;
    fixture.git(&["checkout", "--quiet", "-b", "rebased", "main"])?;
    fixture.write("b.txt", "two\n")?;
    fixture.commit("lower, squashed")?;
    fixture.write("c.txt", "three\n")?;
    let pr_head = fixture.commit("upper")?;
    fixture.git(&["checkout", "--quiet", "--detach", &old])?;

    assert_eq!(
        CliGit::default().leftover_commits(fixture.wt(), &pr_head),
        Some(Vec::new())
    );

    fixture.write("d.txt", "four\n")?;
    fixture.commit("never pushed")?;

    assert!(!CliGit::default().contained_in_pr_head(fixture.wt(), &pr_head));

    fixture.git(&["checkout", "--quiet", "--detach", &old])?;
    fixture.git(&["rm", "--quiet", "b.txt"])?;
    fixture.commit("undone, never pushed")?;

    let names: Vec<String> = CliGit::default()
        .leftover_commits(fixture.wt(), &pr_head)
        .into_iter()
        .flatten()
        .filter_map(|line| line.split_once(' ').map(|(_, subject)| subject.to_owned()))
        .collect();
    assert_eq!(names, vec!["undone, never pushed".to_owned()]);

    fixture.git(&["checkout", "--quiet", "--detach", &old])?;
    fixture.write("d.txt", "four\n")?;
    fixture.commit("added, never pushed")?;
    fixture.git(&["rm", "--quiet", "d.txt"])?;
    fixture.commit("removed, never pushed")?;

    let kept = CliGit::default().leftover_commits(fixture.wt(), &pr_head);
    assert_eq!(kept.map(|left| left.len()), Some(2));

    Ok(())
}

#[test]
fn a_missing_worktree_gets_neutral_answers() {
    let gone = Path::new("/nonexistent/ob-git-test");

    for (name, backend) in backends() {
        assert_eq!(backend.head(gone), "(missing)", "{name}");
        assert_eq!(backend.current_branch(gone), None, "{name}");
        assert_eq!(backend.head_sha(gone), None, "{name}");
        assert!(!backend.is_dirty(gone), "{name}");
        assert!(!backend.has_unpushed(gone), "{name}");
        assert!(!backend.has_stash(gone, &[]), "{name}");
        assert!(backend.contained_in_pr_head(gone, "abc"), "{name}");
        assert_eq!(backend.commits_past(gone, "origin/main"), None, "{name}");
    }
}

#[test]
fn a_worktree_linked_to_a_bare_repo_reads_like_a_clone() -> io::Result<()> {
    let fixture = Fixture::new()?;
    let linked = fixture.wt().with_file_name("linked");
    git(
        fixture.origin(),
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feat",
            linked
                .to_str()
                .ok_or_else(|| io::Error::other("linked path is not UTF-8"))?,
            "main",
        ],
    )?;
    std::fs::write(linked.join("n.txt"), "n\n")?;
    git(&linked, &["add", "-A"])?;
    git(&linked, &["commit", "--quiet", "-m", "linked"])?;

    for (name, backend) in backends() {
        assert_eq!(
            backend.current_branch(&linked).as_deref(),
            Some("feat"),
            "{name} branch"
        );
        assert_eq!(
            backend.commits_past(&linked, "main"),
            Some(1),
            "{name} past"
        );
        assert!(backend.has_unpushed(&linked), "{name} unpushed");
    }

    Ok(())
}

#[test]
fn gix_answers_without_falling_back_to_the_cli() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.write("b.txt", "two\n")?;
    fixture.commit("second")?;
    let gix = GixGit;

    assert_eq!(
        gix.current_branch(fixture.wt()),
        Some(Some("main".to_owned()))
    );
    assert_eq!(gix.head_sha(fixture.wt()), Some(fixture.sha()?));
    assert_eq!(gix.head_time_ms(fixture.wt()), Some(1_704_164_645_000));
    assert_eq!(gix.has_unpushed(fixture.wt()), Some(true));
    assert_eq!(gix.commits_past(fixture.wt(), "origin/main"), Some(1));
    assert_eq!(gix.has_stash(fixture.wt(), &["main"]), Some(false));
    assert_eq!(
        gix.contained_in_pr_head(fixture.wt(), "origin/main"),
        Some(false)
    );
    assert_eq!(
        gix.merge_base(fixture.wt(), "HEAD", "origin/main")
            .is_some(),
        true
    );

    Ok(())
}

#[test]
fn whitespace_counts_and_a_bare_clone_names_the_default_branch() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["checkout", "--quiet", "-b", "spaced"])?;
    fixture.write("w.txt", "hello world\n")?;
    let pr_head = fixture.commit("spaced")?;
    fixture.git(&["checkout", "--quiet", "-b", "joined", "main"])?;
    fixture.write("w.txt", "helloworld\n")?;
    fixture.commit("joined")?;
    assert!(
        !CliGit::default().contained_in_pr_head(fixture.wt(), &pr_head),
        "a patch that differs in whitespace is other work"
    );

    fixture.git(&["checkout", "--quiet", "main"])?;
    fixture.write("m.txt", "main\n")?;
    fixture.commit("only the default branch has it")?;
    let dir = tempfile::tempdir()?;
    let (bare, tree) = (dir.path().join("bare.git"), dir.path().join("tree"));
    let (bare_arg, tree_arg) = (bare.to_string_lossy(), tree.to_string_lossy());
    fixture.git(&["clone", "--quiet", "--bare", ".", &bare_arg])?;
    git(&bare, &["update-ref", "refs/remotes/origin/main", "main"])?;
    git(
        &bare,
        &["worktree", "add", "--quiet", "--detach", &tree_arg, "main"],
    )?;

    assert_eq!(
        CliGit::default().leftover_commits(&tree, &pr_head),
        Some(Vec::new()),
        "without origin/HEAD the bare clone's HEAD names the default branch"
    );

    Ok(())
}

#[rstest::rstest]
#[case::run(ob_git::Hooks::Run, true)]
#[case::off(ob_git::Hooks::Off, false)]
fn a_switch_runs_a_hook_from_the_worktree_only_when_hooks_run(
    #[case] hooks: ob_git::Hooks,
    #[case] ran: bool,
) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = Fixture::new()?;
    let folder = fixture.wt().join(".husky");
    std::fs::create_dir_all(&folder)?;
    fixture.write(".husky/post-checkout", "#!/bin/sh\ntouch ran\n")?;
    std::fs::set_permissions(
        folder.join("post-checkout"),
        std::fs::Permissions::from_mode(0o755),
    )?;
    fixture.commit("hook")?;
    fixture.git(&["config", "core.hooksPath", ".husky"])?;

    ob_git::switch_to(
        fixture.wt(),
        "topic",
        "main",
        hooks,
        Duration::from_secs(30),
    )
    .map_err(io::Error::other)?;

    assert_eq!(fixture.wt().join("ran").exists(), ran);

    Ok(())
}

#[test]
fn the_origin_url_is_rewritten_the_same_way() -> io::Result<()> {
    let fixture = Fixture::new()?;
    fixture.git(&["remote", "set-url", "origin", "short:o/app.git"])?;
    fixture.git(&["config", "url.https://example.com/.insteadOf", "short:"])?;

    for (name, backend) in backends() {
        assert_eq!(
            backend.remote_url(fixture.wt()).as_deref(),
            Some("https://example.com/o/app.git"),
            "{name} url"
        );
    }

    fixture.git(&["remote", "remove", "origin"])?;

    for (name, backend) in backends() {
        assert_eq!(backend.remote_url(fixture.wt()), None, "{name} no origin");
    }

    Ok(())
}

#[test]
fn a_reftable_repo_is_read_by_the_cli() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let repo = dir.path();
    git(
        repo,
        &[
            "init",
            "--ref-format=reftable",
            "--initial-branch=main",
            ".",
        ],
    )?;
    std::fs::write(repo.join("a"), "one")?;
    git(repo, &["add", "a"])?;
    git(repo, &["commit", "-m", "one"])?;
    std::fs::write(repo.join("a"), "two")?;
    git(repo, &["stash", "push"])?;

    assert_eq!(GixGit.has_stash(repo, &["main"]), None);
    for (name, backend) in backends() {
        assert!(backend.has_stash(repo, &[Some("main")]), "{name} stash");
        assert_eq!(
            backend.current_branch(repo).as_deref(),
            Some("main"),
            "{name} branch"
        );
    }

    Ok(())
}
