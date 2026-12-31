//! A diff view reads git again only after the worktree changed.
#![cfg(target_os = "linux")]
#![expect(clippy::expect_used, reason = "a broken fixture must fail the test")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use ob_proto::gui::Scope;
use ob_worktree::{DiffHost, Failure, Git, Signal, SystemGit};
use pretty_assertions::assert_eq;
use rstest::rstest;

const LIMIT: Duration = Duration::from_secs(10);

/// The real git, counting its diffs.
struct Counted {
    git: SystemGit,
    diffs: Arc<AtomicUsize>,
}

impl Git for Counted {
    fn run(&self, dir: &Path, args: &[&str], input: &str) -> Result<String, Failure> {
        if args.contains(&"diff") {
            self.diffs.fetch_add(1, Ordering::Relaxed);
        }
        self.git.run(dir, args, input)
    }

    fn run_indexed(
        &self,
        dir: &Path,
        index: &Path,
        args: &[&str],
        input: &str,
    ) -> Result<String, Failure> {
        self.diffs.fetch_add(1, Ordering::Relaxed);
        self.git.run_indexed(dir, index, args, input)
    }

    fn ignored(&self, dir: &Path, paths: &str) -> Result<String, Failure> {
        self.git.ignored(dir, paths)
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    SystemGit::new(LIMIT).run(dir, args, "").expect("git")
}

fn put(repo: &Path, file: &str, text: &str) {
    let path = repo.join(file);
    std::fs::create_dir_all(path.parent().expect("parent")).expect("folder");
    std::fs::write(path, text).expect("write");
}

struct Fixture {
    _root: tempfile::TempDir,
    repo: PathBuf,
    host: DiffHost<Counted>,
    diffs: Arc<AtomicUsize>,
}

impl Fixture {
    /// Workspace `w`, repo `r`: `a.txt` edited, `*.log` and `target/` ignored, `logs/` holding only an ignored file.
    fn new() -> Self {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        put(&repo, "a.txt", "one\n");
        put(&repo, "src/b.txt", "bee\n");
        put(&repo, ".gitignore", "*.log\ntarget/\n");
        git(&repo, &["init", "-q"]);
        git(&repo, &["config", "user.email", "t@example.com"]);
        git(&repo, &["config", "user.name", "t"]);
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "-qm", "one"]);
        put(&repo, "a.txt", "one\ntwo\n");
        put(&repo, "logs/x.log", "x\n");
        put(&repo, "target/out/y", "y\n");
        let diffs = Arc::default();
        let counted = Counted {
            git: SystemGit::new(LIMIT),
            diffs: Arc::clone(&diffs),
        };
        let host = DiffHost::new(root.path().to_path_buf(), counted, 0).with_reuse(|dir| {
            SystemGit::new(LIMIT)
                .run(dir, &["rev-parse", "HEAD"], "")
                .ok()
        });
        Self {
            _root: root,
            repo,
            host,
            diffs,
        }
    }

    /// The diff, and how many times git diffed for it.
    fn view(&self) -> (String, usize) {
        let before = self.diffs.load(Ordering::Relaxed);
        let view = self.host.view("w", Scope::Uncommitted).expect("view");
        let diff = view.repos.into_iter().map(|repo| repo.diff).collect();
        (
            diff,
            self.diffs.load(Ordering::Relaxed).saturating_sub(before),
        )
    }
}

#[test]
fn an_unchanged_worktree_is_not_diffed_again() {
    let fixture = Fixture::new();
    let (first, _) = fixture.view();
    put(
        &fixture.repo,
        "target/out/z",
        "a write in an ignored folder",
    );

    assert_eq!(fixture.view(), (first, 0));
}

#[test]
fn a_repo_with_nothing_ignored_is_still_watched() {
    let fixture = Fixture::new();
    std::fs::remove_dir_all(fixture.repo.join("target")).expect("remove");
    std::fs::remove_dir_all(fixture.repo.join("logs")).expect("remove");
    let (first, _) = fixture.view();

    assert_eq!(fixture.view(), (first, 0));
}

#[rstest]
#[case::edit("src/b.txt", "bee\nsea\n", "+sea")]
#[case::new_file("src/new.txt", "fresh\n", "+fresh")]
#[case::new_folder("made/deep/new.txt", "deep\n", "+deep")]
#[case::beside_only_ignored_files("logs/new.txt", "beside\n", "+beside")]
#[case::ignore_rules(".gitignore", "target/\n", "b/logs/x.log")]
fn a_change_is_read(#[case] file: &str, #[case] text: &str, #[case] shown: &str) {
    let fixture = Fixture::new();
    fixture.view();

    put(&fixture.repo, file, text);

    let (diff, _) = fixture.view();
    assert!(diff.contains(shown), "{diff}");
}

#[test]
fn a_later_change_in_a_new_folder_is_read() {
    let fixture = Fixture::new();
    fixture.view();
    put(&fixture.repo, "made/new.txt", "first\n");
    fixture.view();

    put(&fixture.repo, "made/new.txt", "second\n");

    let (diff, _) = fixture.view();
    assert!(diff.contains("+second"), "{diff}");
}

#[rstest]
#[case::commit(&["commit", "-qam", "two"])]
#[case::stage(&["add", "a.txt"])]
fn a_change_of_git_state_is_read(#[case] command: &[&str]) {
    let fixture = Fixture::new();
    fixture.view();
    fixture.view();

    git(&fixture.repo, command);

    let (_, diffs) = fixture.view();
    assert!(diffs > 0);
}

#[test]
fn an_edited_file_is_asked_of_git_once_until_a_change() {
    let fixture = Fixture::new();
    let asked = |file| {
        let before = fixture.diffs.load(Ordering::Relaxed);
        let edited = fixture.host.edited(&fixture.repo, file);
        (
            edited,
            fixture.diffs.load(Ordering::Relaxed).saturating_sub(before),
        )
    };
    assert_eq!(asked("a.txt"), (true, 1));
    assert_eq!(asked("src/b.txt"), (false, 0));

    put(&fixture.repo, "src/b.txt", "sea\n");

    assert_eq!(asked("src/b.txt"), (true, 1));
}

#[test]
fn a_file_added_from_an_ignored_folder_is_followed() {
    let fixture = Fixture::new();
    put(&fixture.repo, "out.log/y", "first\n");
    put(&fixture.repo, ".git/info/exclude", "out.log/\n");
    fixture.view();
    git(&fixture.repo, &["add", "-f", "out.log/y"]);
    fixture.view();

    put(&fixture.repo, "out.log/y", "later\n");

    let (diff, _) = fixture.view();
    assert!(diff.contains("+later"), "{diff}");
}

#[test]
fn a_worktree_made_again_at_the_same_path_is_read() {
    let fixture = Fixture::new();
    fixture.view();
    let moved = fixture.repo.with_file_name(".moved");
    std::fs::rename(&fixture.repo, &moved).expect("move");
    git(&moved, &["clone", "-q", ".", "../r"]);
    fixture.view();

    put(&fixture.repo, "a.txt", "anew\n");

    let (diff, _) = fixture.view();
    assert!(diff.contains("+anew"), "{diff}");
}

#[test]
fn an_excludes_file_outside_the_worktree_is_followed() {
    let fixture = Fixture::new();
    let outside = tempfile::NamedTempFile::new().expect("file");
    let path = outside.path().to_str().expect("utf8");
    git(&fixture.repo, &["config", "core.excludesFile", path]);
    put(&fixture.repo, "src/new.txt", "fresh\n");
    assert!(fixture.view().0.contains("+fresh"));

    std::fs::write(outside.path(), "new.txt\n").expect("write");

    let (diff, _) = fixture.view();
    assert!(!diff.contains("+fresh"), "{diff}");
}

#[test]
fn a_repo_holding_another_as_a_link_is_always_read() {
    let fixture = Fixture::new();
    let inner = fixture.repo.join("inner");
    put(&inner, "c.txt", "c\n");
    git(&inner, &["init", "-q"]);
    git(&inner, &["add", "-A"]);
    git(
        &inner,
        &[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "c",
        ],
    );
    git(&fixture.repo, &["add", "inner"]);
    fixture.view();

    let (_, diffs) = fixture.view();

    assert!(diffs > 0);
}

#[test]
fn a_worktree_that_stops_being_watchable_gets_no_stamp_again() {
    let fixture = Fixture::new();
    let inner = fixture.repo.join("inner");
    put(&inner, "c.txt", "c\n");
    git(&inner, &["init", "-q"]);
    git(&inner, &["add", "-A"]);
    git(
        &inner,
        &[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "c",
        ],
    );
    let (signal, run) = (Signal::default(), SystemGit::new(LIMIT));
    assert!(signal.stamp(&run, &fixture.repo).is_some());

    git(&fixture.repo, &["add", "inner"]);

    assert_eq!(signal.stamp(&run, &fixture.repo), None);
    assert_eq!(signal.stamp(&run, &fixture.repo), None);
}

#[test]
fn a_worktree_config_written_later_moves_the_stamp() {
    let fixture = Fixture::new();
    let (signal, run) = (Signal::default(), SystemGit::new(LIMIT));
    let before = signal.stamp(&run, &fixture.repo);

    put(
        &fixture.repo,
        ".git/config.worktree",
        "[core]\n\tautocrlf = true\n",
    );

    assert_ne!(signal.stamp(&run, &fixture.repo), before);
}

#[test]
fn a_soft_reset_is_read() {
    let fixture = Fixture::new();
    git(&fixture.repo, &["commit", "-qam", "two"]);
    assert_eq!(fixture.view().0, "");

    git(&fixture.repo, &["reset", "-q", "--soft", "HEAD~1"]);

    let (diff, _) = fixture.view();
    assert!(diff.contains("+two"), "{diff}");
}
