//! The diff of a workspace and the hunk actions on it: stage, unstage and revert, one at a time per worktree.
//!
//! A workspace folder holds one git worktree per repo. The diff is the text of `git diff HEAD` of each, and a hunk action is
//! one `git apply` of a one-hunk patch. Every frontend and every agent works in the same tree, so obd runs the actions of
//! a worktree one after another: two frontends that send the same hunk get one effect and one refusal from git.

use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::error::Failure;
use crate::runner::Git;

/// What a hunk action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PatchKind {
    /// Adds the hunk of the working-tree diff to the index.
    Stage,
    /// Takes the hunk of the staged diff out of the index.
    Unstage,
    /// Undoes the hunk of the working-tree diff in the files.
    Revert,
}

impl PatchKind {
    /// The arguments of `git apply` that do it, with the patch on stdin.
    #[must_use]
    pub const fn git_args(self) -> &'static [&'static str] {
        match self {
            Self::Stage => &["apply", "--cached", "--recount", "-"],
            Self::Unstage => &["apply", "--cached", "--reverse", "--recount", "-"],
            Self::Revert => &["apply", "--reverse", "--recount", "-"],
        }
    }
}

/// The arguments of the `diff.patch` action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchArgs {
    /// The workspace.
    pub ws: String,
    /// The repo folder inside the workspace the patch applies to.
    pub repo: String,
    /// What to do with it.
    pub action: PatchKind,
    /// A patch of one hunk, as `git apply` takes it.
    pub patch: String,
}

/// One repo's part of a workspace diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepoDiff {
    /// The repo folder, relative to the workspace.
    pub repo: String,
    /// The text of `git diff HEAD`.
    pub diff: String,
}

/// How much a held review finding matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tier {
    /// Must change.
    ChangeRequested,
    /// Small.
    Nit,
    /// Worth doing later.
    Future,
}

/// A review finding held for the user to post, as far as a diff shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HeldMark {
    /// The path of the file, relative to its repo.
    pub file: String,
    /// The line in the new file.
    pub line: usize,
    /// How much it matters.
    pub severity: Tier,
    /// Whether the review sends it.
    pub keep: bool,
    /// What it says. Reviewer text, never trusted.
    pub summary: String,
}

/// `GET /view/diff/<ws>`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffView {
    /// Each repo of the workspace, in name order.
    pub repos: Vec<RepoDiff>,
    /// The review findings held for the workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldMark>,
    /// Whether `repos` holds the branch's commits and not the working tree, so no hunk of it can be applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub branch: bool,
}

/// Reads the findings held for a workspace.
type HeldReader = Box<dyn Fn(&str) -> Vec<HeldMark> + Send + Sync>;

#[derive(Debug)]
struct Watch {
    last_read: Instant,
    seen: Option<u64>,
}

/// The diffs of the workspaces under one root, and the lock of each worktree.
pub struct DiffHost<G: Git> {
    root: PathBuf,
    git: G,
    max_patch: usize,
    locks: Mutex<HashMap<PathBuf, Arc<Mutex<()>>>>,
    watched: Mutex<HashMap<String, Watch>>,
    held: HeldReader,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A workspace or repo name that cannot leave its folder.
fn plain(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', '\0'])
}

fn fingerprint(view: &DiffView) -> u64 {
    let mut hasher = DefaultHasher::new();
    for repo in &view.repos {
        repo.repo.hash(&mut hasher);
        repo.diff.hash(&mut hasher);
    }
    view.held.hash(&mut hasher);
    view.branch.hash(&mut hasher);
    hasher.finish()
}

impl<G: Git> std::fmt::Debug for DiffHost<G> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("DiffHost")
            .field("root", &self.root)
            .finish_non_exhaustive()
    }
}

impl<G: Git> DiffHost<G> {
    /// A host over the workspaces in `root`. A patch larger than `max_patch` bytes is refused.
    #[must_use]
    pub fn new(root: PathBuf, git: G, max_patch: usize) -> Self {
        Self {
            root,
            git,
            max_patch,
            locks: Mutex::new(HashMap::new()),
            watched: Mutex::new(HashMap::new()),
            held: Box::new(|_| Vec::new()),
        }
    }

    /// Reads held findings with `held`: a workspace that has some shows its branch diff with them.
    #[must_use]
    pub fn with_held(
        mut self,
        held: impl Fn(&str) -> Vec<HeldMark> + Send + Sync + 'static,
    ) -> Self {
        self.held = Box::new(held);
        self
    }

    /// The folders of workspace `ws` that are git worktrees: each has a `.git` entry. Sorted by name.
    fn repos(&self, ws: &str) -> Result<Vec<(String, PathBuf)>, Failure> {
        if !plain(ws) {
            return Err(Failure::new(format!("{ws:?} is not a workspace name")));
        }
        let folder = self.root.join(ws);
        let entries = std::fs::read_dir(&folder)
            .map_err(|error| Failure::new(format!("{}: {error}", folder.display())))?;
        let mut repos: Vec<(String, PathBuf)> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.join(".git").exists())
            .filter_map(|path| {
                let name = path.file_name()?.to_str()?.to_owned();
                Some((name, path))
            })
            .collect();
        repos.sort();
        Ok(repos)
    }

    fn read(&self, ws: &str) -> Result<DiffView, Failure> {
        let held = if plain(ws) {
            (self.held)(ws)
        } else {
            Vec::new()
        };
        if held.is_empty() {
            return self.tree_view(ws);
        }
        Ok(DiffView {
            held,
            branch: true,
            ..self.branch_view(ws)?
        })
    }

    fn tree_view(&self, ws: &str) -> Result<DiffView, Failure> {
        let mut repos = Vec::new();
        for (name, dir) in self.repos(ws)? {
            let diff = self
                .git
                .run(&dir, &["diff", "--no-color", "--no-ext-diff", "HEAD"], "")?;
            repos.push(RepoDiff { repo: name, diff });
        }
        Ok(DiffView {
            repos,
            ..DiffView::default()
        })
    }

    /// The branch the repo's work is compared against: the remote's default branch, else `origin/main` or `origin/master`.
    fn default_ref(&self, dir: &Path) -> Option<String> {
        let named = self
            .git
            .run(
                dir,
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
                "",
            )
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|name| !name.is_empty());
        named.or_else(|| {
            ["origin/main", "origin/master"]
                .into_iter()
                .find_map(|name| {
                    self.git
                        .run(dir, &["rev-parse", "--verify", "--quiet", name], "")
                        .ok()
                        .map(|_| name.to_owned())
                })
        })
    }

    /// The committed changes of each repo of `ws` against the merge base with the remote's default branch: what a branch review looks at.
    /// A repo with no such branch, or no common ancestor, has an empty diff. It does not join the watch list.
    ///
    /// # Errors
    /// The workspace name is not plain, its folder cannot be read, or git failed on the diff itself.
    pub fn branch_view(&self, ws: &str) -> Result<DiffView, Failure> {
        let mut repos = Vec::new();
        for (name, dir) in self.repos(ws)? {
            let base = self.default_ref(&dir).and_then(|default| {
                self.git
                    .run(&dir, &["merge-base", "HEAD", &default], "")
                    .ok()
                    .map(|text| text.trim().to_owned())
                    .filter(|sha| !sha.is_empty())
            });
            let diff = match base {
                Some(sha) => self.git.run(
                    &dir,
                    &["diff", "--no-color", "--no-ext-diff", &sha, "HEAD"],
                    "",
                )?,
                None => String::new(),
            };
            repos.push(RepoDiff { repo: name, diff });
        }
        Ok(DiffView {
            repos,
            ..DiffView::default()
        })
    }

    /// The diff of `ws` now. Reading it puts the workspace on the watch list until its time runs out.
    ///
    /// # Errors
    /// The workspace name is not plain, its folder cannot be read, or git failed.
    pub fn view(&self, ws: &str, now: Instant) -> Result<DiffView, Failure> {
        let view = self.read(ws)?;
        let print = fingerprint(&view);
        locked(&self.watched)
            .entry(ws.to_owned())
            .and_modify(|watch| watch.last_read = now)
            .or_insert(Watch {
                last_read: now,
                seen: Some(print),
            });
        Ok(view)
    }

    /// Applies one hunk action to the worktree it names, after every earlier action on that worktree.
    ///
    /// # Errors
    /// A name that leaves its folder, a repo that is not a worktree, a patch past the size limit, or git's refusal.
    pub fn patch(&self, args: &PatchArgs) -> Result<(), Failure> {
        if args.patch.len() > self.max_patch {
            return Err(Failure::new(format!(
                "the patch is larger than {} bytes",
                self.max_patch
            )));
        }
        if !plain(&args.repo) {
            return Err(Failure::new(format!("{:?} is not a repo name", args.repo)));
        }
        let (_, dir) = self
            .repos(&args.ws)?
            .into_iter()
            .find(|(name, _)| *name == args.repo)
            .ok_or_else(|| Failure::new(format!("{} is not a repo of {}", args.repo, args.ws)))?;
        let lock = Arc::clone(locked(&self.locks).entry(dir.clone()).or_default());
        let _turn = locked(&lock);
        self.git
            .run(&dir, args.action.git_args(), &args.patch)
            .map(drop)
    }

    /// The watched workspaces whose diff moved since it was last seen, once each. A workspace not read for `ttl` is dropped
    /// from the list.
    pub fn changed(&self, now: Instant, ttl: Duration) -> Vec<String> {
        let names = self.expire(now, ttl);
        let mut moved = Vec::new();
        for ws in names {
            let Ok(view) = self.read(&ws) else { continue };
            let print = fingerprint(&view);
            if self.note_seen(&ws, print) {
                moved.push(ws);
            }
        }
        moved
    }

    /// Drops the workspaces not read for `ttl` and names the rest, sorted.
    fn expire(&self, now: Instant, ttl: Duration) -> Vec<String> {
        let mut watched = locked(&self.watched);
        watched.retain(|_, watch| now.saturating_duration_since(watch.last_read) < ttl);
        let mut names: Vec<String> = watched.keys().cloned().collect();
        drop(watched);
        names.sort();
        names
    }

    /// Records what was last seen of `ws`; true when it differs from the record.
    fn note_seen(&self, ws: &str, print: u64) -> bool {
        let mut watched = locked(&self.watched);
        let Some(watch) = watched.get_mut(ws) else {
            return false;
        };
        let moved = watch.seen != Some(print);
        watch.seen = Some(print);
        drop(watched);
        moved
    }

    /// The folder that holds the workspaces.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use pretty_assertions::assert_eq;

    use super::*;
    use crate::runner::SystemGit;

    const LIMIT: Duration = Duration::from_secs(10);

    fn git(dir: &Path, args: &[&str]) -> String {
        SystemGit::new(LIMIT).run(dir, args, "").unwrap_or_default()
    }

    /// A workspace `w` with one repo `r` holding `a.txt` committed as `one\ntwo\n` and edited to `one\nthree\n`.
    fn fixture() -> (tempfile::TempDir, DiffHost<SystemGit>, PathBuf) {
        let root = tempfile::tempdir().expect("tempdir");
        let repo = root.path().join("w").join("r");
        std::fs::create_dir_all(&repo).expect("repo dir");
        for args in [
            &["init", "-q"][..],
            &["config", "user.email", "t@example.com"],
            &["config", "user.name", "t"],
        ] {
            git(&repo, args);
        }
        std::fs::write(repo.join("a.txt"), "one\ntwo\n").expect("write");
        git(&repo, &["add", "a.txt"]);
        git(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "first"],
        );
        std::fs::write(repo.join("a.txt"), "one\nthree\n").expect("edit");
        let host = DiffHost::new(root.path().to_path_buf(), SystemGit::new(LIMIT), 1 << 20);
        (root, host, repo)
    }

    const HUNK: &str = "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1,2 +1,2 @@\n one\n-two\n+three\n";

    fn stage(ws: &str, repo: &str) -> PatchArgs {
        PatchArgs {
            ws: ws.to_owned(),
            repo: repo.to_owned(),
            action: PatchKind::Stage,
            patch: HUNK.to_owned(),
        }
    }

    #[test]
    fn the_view_holds_the_diff_of_each_repo_and_a_staged_hunk_leaves_it_in_the_index() {
        let (_root, host, repo) = fixture();
        let view = host.view("w", Instant::now()).expect("view");
        assert_eq!(
            view.repos
                .iter()
                .map(|part| (part.repo.as_str(), part.diff.contains("+three")))
                .collect::<Vec<_>>(),
            [("r", true)]
        );
        assert_eq!(host.patch(&stage("w", "r")), Ok(()));
        assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "a.txt\n");
        let undone = PatchArgs {
            action: PatchKind::Unstage,
            ..stage("w", "r")
        };
        assert_eq!(host.patch(&undone), Ok(()));
        assert_eq!(git(&repo, &["diff", "--cached", "--name-only"]), "");
        let revert = PatchArgs {
            action: PatchKind::Revert,
            ..stage("w", "r")
        };
        assert_eq!(host.patch(&revert), Ok(()));
        assert_eq!(
            std::fs::read_to_string(repo.join("a.txt")).unwrap_or_default(),
            "one\ntwo\n"
        );
    }

    #[test]
    fn the_branch_view_holds_the_commits_after_the_merge_base_and_not_the_edits() {
        let (_root, host, repo) = fixture();
        git(&repo, &["checkout", "-q", "-b", "main"]);
        git(&repo, &["stash", "-q"]);
        git(&repo, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git(
            &repo,
            &[
                "symbolic-ref",
                "refs/remotes/origin/HEAD",
                "refs/remotes/origin/main",
            ],
        );
        git(&repo, &["checkout", "-q", "-b", "feature"]);
        std::fs::write(repo.join("b.txt"), "committed\n").expect("write");
        git(&repo, &["add", "b.txt"]);
        git(
            &repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "second"],
        );
        std::fs::write(repo.join("c.txt"), "loose\n").expect("write");
        git(&repo, &["add", "c.txt"]);

        let view = host.branch_view("w").expect("view");

        assert_eq!(
            view.repos
                .iter()
                .map(|part| (
                    part.diff.contains("+committed"),
                    part.diff.contains("loose")
                ))
                .collect::<Vec<_>>(),
            [(true, false)]
        );
    }

    /// Commits `b.txt` on a branch cut from a default branch holding the fixture's first commit.
    fn committed_branch(repo: &Path) {
        for args in [
            &["checkout", "-q", "--", "a.txt"][..],
            &["update-ref", "refs/remotes/origin/main", "HEAD"],
            &["checkout", "-q", "-b", "feature"],
        ] {
            git(repo, args);
        }
        std::fs::write(repo.join("b.txt"), "committed\n").expect("write");
        git(repo, &["add", "b.txt"]);
        git(
            repo,
            &["-c", "commit.gpgsign=false", "commit", "-q", "-m", "second"],
        );
    }

    fn mark(keep: bool) -> HeldMark {
        HeldMark {
            file: "b.txt".to_owned(),
            line: 1,
            severity: Tier::Nit,
            keep,
            summary: "why".to_owned(),
        }
    }

    #[test]
    fn held_findings_put_the_branch_diff_in_the_view_and_a_toggle_is_a_move() {
        let (_root, host, repo) = fixture();
        committed_branch(&repo);
        let keep = Arc::new(Mutex::new(true));
        let read = Arc::clone(&keep);
        let host = host.with_held(move |_| vec![mark(*locked(&read))]);
        let (start, ttl) = (Instant::now(), Duration::from_secs(60));

        let view = host.view("w", start).expect("view");
        assert_eq!(
            (
                view.branch,
                view.held,
                view.repos
                    .iter()
                    .any(|part| part.diff.contains("+committed"))
            ),
            (true, vec![mark(true)], true)
        );
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        *locked(&keep) = false;
        assert_eq!(host.changed(start, ttl), ["w"]);
    }

    #[test]
    fn a_repo_with_no_default_branch_has_an_empty_branch_view() {
        let (_root, host, _repo) = fixture();

        let view = host.branch_view("w").expect("view");

        assert_eq!(
            view.repos
                .iter()
                .map(|part| part.diff.as_str())
                .collect::<Vec<_>>(),
            [""]
        );
    }

    #[test]
    fn two_frontends_sending_one_hunk_get_one_effect_and_one_refusal() {
        let (_root, host, repo) = fixture();
        let host = Arc::new(host);
        let gate = Arc::new(Barrier::new(2));
        let workers: Vec<_> = (0..2)
            .map(|_| {
                let (host, gate) = (Arc::clone(&host), Arc::clone(&gate));
                std::thread::spawn(move || {
                    gate.wait();
                    host.patch(&stage("w", "r"))
                })
            })
            .collect();
        let mut done = 0;
        for worker in workers {
            if worker.join().is_ok_and(|result| result.is_ok()) {
                done += 1;
            }
        }
        assert_eq!(
            (done, git(&repo, &["diff", "--cached", "--name-only"])),
            (1, "a.txt\n".to_owned())
        );
    }

    #[test]
    fn names_that_leave_the_folder_and_oversized_patches_are_refused() {
        let (_root, host, _repo) = fixture();
        assert_eq!(
            [
                host.patch(&stage("..", "r")).is_err(),
                host.patch(&stage("w", "../r")).is_err(),
                host.patch(&stage("w", "missing")).is_err(),
                host.view("a/b", Instant::now()).is_err(),
            ],
            [true; 4]
        );
        let small = DiffHost::new(host.root().to_path_buf(), SystemGit::new(LIMIT), 8);
        assert_eq!(
            small.patch(&stage("w", "r")),
            Err(Failure::new("the patch is larger than 8 bytes"))
        );
    }

    #[test]
    fn a_watched_workspace_reports_a_move_once_and_is_dropped_when_not_read() {
        let (_root, host, repo) = fixture();
        let start = Instant::now();
        let ttl = Duration::from_secs(60);
        host.view("w", start).expect("view");
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        std::fs::write(repo.join("a.txt"), "one\nfour\n").expect("edit");
        assert_eq!(host.changed(start, ttl), ["w"]);
        assert_eq!(host.changed(start, ttl), Vec::<String>::new());
        std::fs::write(repo.join("a.txt"), "one\nfive\n").expect("edit");
        assert_eq!(host.changed(start + ttl, ttl), Vec::<String>::new());
    }

    #[test]
    fn a_read_after_a_move_does_not_hide_it_from_the_watch() {
        let (_root, host, repo) = fixture();
        let start = Instant::now();
        let ttl = Duration::from_secs(60);
        host.view("w", start).expect("view");
        std::fs::write(repo.join("a.txt"), "one\nfour\n").expect("edit");
        host.view("w", start)
            .expect("another frontend reads the new diff");
        assert_eq!(host.changed(start, ttl), ["w"]);
    }
}
