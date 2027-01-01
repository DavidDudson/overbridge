//! What the watch tick reads from the host for one workspace.
//!
//! That is whether every claimed worktree holds nothing unsaved (`git_clean`), and whether its agent is up
//! (`agent_up`). Git runs through `Git`, so tests see the command lines without a repo.

use ob_proto::state_view::{StateError, Workspaces};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_git::GitRead as _;
use ob_pty::supervise::read_launcher;
use serde_json::Value;

/// The longest one git call may run. The TS `run` waits 15 minutes, which would hold a whole tick.
pub(crate) const GIT_TIMEOUT: Duration = Duration::from_secs(60);

/// One repo a workspace claims: its worktree and the branch the claim names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Claim {
    pub worktree: PathBuf,
    pub branch: Option<String>,
}

/// The claims of `ws` in a parsed `state.json`; a worktree is `<root>/<ws>/<repo>` (`worktreePath`). None when the state has no
/// such workspace (`getWorkspace` throws there).
#[must_use]
pub(crate) fn claims_from_state(state: &Value, root: &Path, ws: &str) -> Option<Vec<Claim>> {
    let read = || -> Result<Option<Vec<Claim>>, StateError> {
        let Some(record) = Workspaces::of(state)?.record(ws)? else {
            return Ok(None);
        };
        // a record that writes no `repos` is not one that claims nothing
        if !record.has("repos") {
            return Ok(None);
        }

        record
            .claims()?
            .into_iter()
            .map(|claim| {
                Ok(Claim {
                    worktree: root.join(ws).join(claim.repo()),
                    branch: claim.branch()?.map(str::to_owned),
                })
            })
            .collect::<Result<_, _>>()
            .map(Some)
    };

    read()
        .inspect_err(|error| crate::state_read::report(error))
        .ok()
        .flatten()
}

/// One git call in a worktree: whether git succeeded, and its stdout.
pub(crate) trait Git {
    fn run(&self, wt: &Path, args: &[&str]) -> (bool, String);

    /// Whether a stash names one of `branches`, read in process; `None` when only git can tell.
    fn stashed(&self, _wt: &Path, _branches: &[&str]) -> Option<bool> {
        None
    }
}

/// The git CLI with a time limit per call, as `git -C <wt> <args>`.
#[derive(Debug)]
pub(crate) struct SystemGit;

impl Git for SystemGit {
    fn run(&self, wt: &Path, args: &[&str]) -> (bool, String) {
        ob_git::run_git(Some(wt), args, GIT_TIMEOUT)
            .map_or((false, String::new()), |output| (output.ok, output.stdout))
    }

    fn stashed(&self, wt: &Path, branches: &[&str]) -> Option<bool> {
        ob_git::GixGit.has_stash(wt, branches)
    }
}

/// The branch checked out in each worktree, read once and held for one watch pass.
#[derive(Debug, Default)]
pub(crate) struct Heads(RefCell<BTreeMap<PathBuf, Option<String>>>);

impl Heads {
    /// None for a missing folder, a detached HEAD or a failed read. Read in process; git runs only
    /// for a layout gix cannot read.
    pub(crate) fn branch(&self, wt: &Path) -> Option<String> {
        self.branch_by(wt, |wt| ob_git::Git::default().current_branch(wt))
    }

    fn branch_by(&self, wt: &Path, read: impl FnOnce(&Path) -> Option<String>) -> Option<String> {
        self.0
            .borrow_mut()
            .entry(wt.to_owned())
            .or_insert_with(|| wt.exists().then(|| read(wt)).flatten())
            .clone()
    }
}

/// Run git: stdout trimmed, and whether git succeeded.
fn git(exec: &dyn Git, wt: &Path, args: &[&str]) -> (bool, String) {
    let (ok, stdout) = exec.run(wt, args);

    (ok, stdout.trim().to_owned())
}

/// `git.isDirty`: any porcelain output. A failed git prints nothing, so it reads as clean, as in TS.
fn is_dirty(exec: &dyn Git, wt: &Path) -> bool {
    wt.exists() && !git(exec, wt, &["status", "--porcelain"]).1.is_empty()
}

/// `git.hasUnpushed`: HEAD holds commits no remote branch has; a git error counts as unpushed.
fn has_unpushed(exec: &dyn Git, wt: &Path) -> bool {
    if !wt.exists() {
        return false;
    }
    let (ok, out) = git(
        exec,
        wt,
        &["rev-list", "--count", "HEAD", "--not", "--remotes"],
    );

    !ok || out != "0"
}

/// `git.hasStash`: a stash was made on the claimed branch or the checked-out one; a git error counts as a stash.
fn has_stash(exec: &dyn Git, wt: &Path, branch: Option<&str>, heads: &Heads) -> bool {
    if !wt.exists() {
        return false;
    }
    let current = heads.branch(wt).unwrap_or_else(|| "(no branch)".to_owned());
    let names: Vec<&str> = branch
        .into_iter()
        .chain(std::iter::once(current.as_str()))
        .filter(|second| !second.is_empty())
        .collect();

    if let Some(stashed) = exec.stashed(wt, &names) {
        return stashed;
    }
    let (ok, list) = git(exec, wt, &["stash", "list", "--format=%gs"]);

    if !ok {
        return true;
    }

    list.split('\n').any(|line| {
        names.iter().any(|second| {
            line.starts_with(&format!("On {second}:"))
                || line.starts_with(&format!("WIP on {second}:"))
        })
    })
}

/// No claimed repo holds uncommitted changes, unpushed commits or a stash.
///
/// A claim whose worktree is missing has nothing to lose. `git status` costs the most, so it runs
/// only when nothing else decides. Stops at the first unsaved repo.
#[must_use]
pub(crate) fn git_clean(claims: &[Claim], exec: &dyn Git, heads: &Heads) -> bool {
    claims.iter().all(|ch| {
        !has_stash(exec, &ch.worktree, ch.branch.as_deref(), heads)
            && !has_unpushed(exec, &ch.worktree)
            && !is_dirty(exec, &ch.worktree)
    })
}

/// Whether `ws` has an agent up: a live supervisor.
pub(crate) fn agent_up(meta: &Path, ws: &str, alive: &dyn Fn(u32) -> bool) -> bool {
    read_launcher(meta, ws).is_some_and(|launcher| alive(launcher.pid))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use serde_json::json;

    /// Answers each git call by its subcommand, and logs the calls.
    struct FakeGit {
        status: (bool, &'static str),
        rev_list: (bool, &'static str),
        stash: (bool, &'static str),
        branch: &'static str,
        calls: RefCell<Vec<String>>,
    }

    impl FakeGit {
        fn clean() -> Self {
            Self {
                status: (true, ""),
                rev_list: (true, "0\n"),
                stash: (true, ""),
                branch: "feat",
                calls: RefCell::default(),
            }
        }
    }

    impl Git for FakeGit {
        fn run(&self, _wt: &Path, args: &[&str]) -> (bool, String) {
            self.calls.borrow_mut().push(args.join(" "));
            let (ok, stdout) = match args.first().copied() {
                Some("status") => self.status,
                Some("rev-list") => self.rev_list,
                Some("stash") => self.stash,
                other => panic!("unexpected git {other:?}"),
            };

            (ok, stdout.to_owned())
        }
    }

    /// The head the pass already read for `dir`.
    fn heads(dir: &tempfile::TempDir, branch: &str) -> Heads {
        let heads = Heads::default();
        heads.branch_by(dir.path(), |_| {
            (!branch.is_empty()).then(|| branch.to_owned())
        });
        heads
    }

    #[test]
    fn a_head_is_read_once_and_never_for_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        let held = Heads::default();
        let reads = std::cell::Cell::new(0);
        let read = |_: &Path| {
            reads.set(reads.get() + 1);
            Some("feat".to_owned())
        };

        assert_eq!(held.branch_by(dir.path(), read), Some("feat".to_owned()));
        assert_eq!(held.branch_by(dir.path(), read), Some("feat".to_owned()));
        assert_eq!(held.branch_by(&dir.path().join("gone"), read), None);
        assert_eq!(reads.get(), 1);
    }

    fn claim(dir: &tempfile::TempDir, branch: Option<&str>) -> Vec<Claim> {
        vec![Claim {
            worktree: dir.path().to_owned(),
            branch: branch.map(str::to_owned),
        }]
    }

    fn with(file: impl FnOnce(&mut FakeGit)) -> FakeGit {
        let mut group = FakeGit::clean();
        file(&mut group);
        group
    }

    #[test]
    fn git_clean_cases() {
        let cases: Vec<(&str, FakeGit, Option<&str>, bool)> = vec![
            ("nothing unsaved", FakeGit::clean(), Some("feat"), true),
            (
                "dirty",
                with(|group| group.status = (true, " M a\n")),
                Some("feat"),
                false,
            ),
            (
                "failed status reads clean",
                with(|group| group.status = (false, "")),
                Some("feat"),
                true,
            ),
            (
                "unpushed commits",
                with(|group| group.rev_list = (true, "2")),
                Some("feat"),
                false,
            ),
            (
                "failed rev-list is unpushed",
                with(|group| group.rev_list = (false, "")),
                Some("feat"),
                false,
            ),
            (
                "stash on the claimed branch",
                with(|group| group.stash = (true, "On feat: wip\n")),
                Some("feat"),
                false,
            ),
            (
                "WIP stash on the checked-out branch",
                with(|group| {
                    group.stash = (true, "WIP on other: abc msg\n");
                    group.branch = "other";
                }),
                Some("feat"),
                false,
            ),
            (
                "stash on another branch",
                with(|group| {
                    group.stash = (true, "On other: wip\nWIP on main: x\n");
                }),
                Some("feat"),
                true,
            ),
            (
                "branch prefix is not a match",
                with(|group| group.stash = (true, "On feature: wip\n")),
                Some("feat"),
                true,
            ),
            (
                "failed stash list counts as a stash",
                with(|group| group.stash = (false, "")),
                Some("feat"),
                false,
            ),
            (
                "detached head reads as (no branch)",
                with(|group| {
                    group.branch = "";
                    group.stash = (true, "On (no branch): x\n");
                }),
                None,
                false,
            ),
        ];

        for (name, fake, branch, want) in cases {
            let dir = tempfile::tempdir().unwrap();
            let held = heads(&dir, fake.branch);
            assert_eq!(
                git_clean(&claim(&dir, branch), &fake, &held),
                want,
                "{name}"
            );
        }
    }

    #[test]
    fn git_clean_stops_at_the_first_unsaved_check_and_skips_missing_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let stashed = with(|group| group.stash = (true, "On feat: wip"));

        assert!(!git_clean(
            &claim(&dir, Some("feat")),
            &stashed,
            &Heads::default()
        ));
        assert_eq!(*stashed.calls.borrow(), vec!["stash list --format=%gs"]);

        let missing = FakeGit::clean();
        let gone = vec![Claim {
            worktree: dir.path().join("absent"),
            branch: Some("feat".to_owned()),
        }];

        assert!(git_clean(&gone, &missing, &Heads::default()));
        assert!(missing.calls.borrow().is_empty());
        assert!(git_clean(&[], &missing, &Heads::default()));
    }

    #[test]
    fn claims_come_from_state() {
        let state = json!({"workspaces": {"w": {"repos": {
            "a": {"branch": "feat/a"}, "b": {}
        }}}});
        let got: BTreeMap<_, _> = claims_from_state(&state, Path::new("/r"), "w")
            .unwrap()
            .into_iter()
            .map(|ch| (ch.worktree, ch.branch))
            .collect();

        assert_eq!(
            got,
            BTreeMap::from([
                (PathBuf::from("/r/w/a"), Some("feat/a".to_owned())),
                (PathBuf::from("/r/w/b"), None),
            ])
        );
        assert_eq!(claims_from_state(&state, Path::new("/r"), "x"), None);
    }

    #[test]
    fn only_a_live_supervisor_counts_as_an_agent() {
        let dir = tempfile::tempdir().unwrap();
        let meta = dir.path();
        std::fs::create_dir_all(meta.join("agent")).unwrap();
        std::fs::write(
            meta.join("agent").join("ws1.launcher.json"),
            r#"{"pid":7,"child":7}"#,
        )
        .unwrap();

        assert_eq!(
            [
                agent_up(meta, "ws1", &|pid| pid == 7),
                agent_up(meta, "ws1", &|_pid| false),
                agent_up(meta, "ws2", &|_pid| true),
            ],
            [true, false, false]
        );
    }
}
