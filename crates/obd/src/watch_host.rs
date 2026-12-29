//! What the watch tick reads from the host for one workspace.
//!
//! That is whether every claimed worktree holds nothing unsaved (`git_clean`), and whether its agent is up
//! (`agent_up`). Git runs through `Git`, so tests see the command lines without a repo.

use std::path::{Path, PathBuf};
use std::time::Duration;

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
    let repos = state
        .get("workspaces")?
        .get(ws)?
        .get("repos")?
        .as_object()?;

    Some(
        repos
            .iter()
            .map(|(repo, claim)| Claim {
                worktree: root.join(ws).join(repo),
                branch: claim
                    .get("branch")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect(),
    )
}

/// One git call in a worktree: whether git succeeded, and its stdout.
pub(crate) trait Git {
    fn run(&self, wt: &Path, args: &[&str]) -> (bool, String);
}

/// The git CLI with a time limit per call, as `git -C <wt> <args>`.
#[derive(Debug)]
pub(crate) struct SystemGit;

impl Git for SystemGit {
    fn run(&self, wt: &Path, args: &[&str]) -> (bool, String) {
        ob_git::run_git(Some(wt), args, GIT_TIMEOUT)
            .map_or((false, String::new()), |output| (output.ok, output.stdout))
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

/// `git.currentBranch`: empty output (detached HEAD, git error) is none.
fn current_branch(exec: &dyn Git, wt: &Path) -> Option<String> {
    let name = git(exec, wt, &["branch", "--show-current"]).1;

    (wt.exists() && !name.is_empty()).then_some(name)
}

/// `git.hasStash`: a stash was made on the claimed branch or the checked-out one; a git error counts as a stash.
fn has_stash(exec: &dyn Git, wt: &Path, branch: Option<&str>) -> bool {
    if !wt.exists() {
        return false;
    }
    let (ok, list) = git(exec, wt, &["stash", "list", "--format=%gs"]);

    if !ok {
        return true;
    }
    let current = current_branch(exec, wt).unwrap_or_else(|| "(no branch)".to_owned());
    let names: Vec<&str> = branch
        .into_iter()
        .chain(std::iter::once(current.as_str()))
        .filter(|second| !second.is_empty())
        .collect();

    list.split('\n').any(|line| {
        names.iter().any(|second| {
            line.starts_with(&format!("On {second}:"))
                || line.starts_with(&format!("WIP on {second}:"))
        })
    })
}

/// No claimed repo holds uncommitted changes, unpushed commits or a stash.
///
/// A claim whose worktree is missing has nothing to lose. Checks run in the TS order and stop at
/// the first unsaved repo.
#[must_use]
pub(crate) fn git_clean(claims: &[Claim], exec: &dyn Git) -> bool {
    claims.iter().all(|ch| {
        !is_dirty(exec, &ch.worktree)
            && !has_unpushed(exec, &ch.worktree)
            && !has_stash(exec, &ch.worktree, ch.branch.as_deref())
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
    use std::collections::BTreeMap;

    /// Answers each git call by its subcommand, and logs the calls.
    struct FakeGit {
        status: (bool, &'static str),
        rev_list: (bool, &'static str),
        stash: (bool, &'static str),
        branch: (bool, &'static str),
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeGit {
        fn clean() -> Self {
            Self {
                status: (true, ""),
                rev_list: (true, "0\n"),
                stash: (true, ""),
                branch: (true, "feat\n"),
                calls: std::cell::RefCell::default(),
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
                Some("branch") => self.branch,
                other => panic!("unexpected git {other:?}"),
            };

            (ok, stdout.to_owned())
        }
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
                    group.branch = (true, "other\n");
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
                    group.branch = (true, "");
                    group.stash = (true, "On (no branch): x\n");
                }),
                None,
                false,
            ),
        ];

        for (name, fake, branch, want) in cases {
            let dir = tempfile::tempdir().unwrap();
            assert_eq!(git_clean(&claim(&dir, branch), &fake), want, "{name}");
        }
    }

    #[test]
    fn git_clean_stops_at_the_first_unsaved_check_and_skips_missing_worktrees() {
        let dir = tempfile::tempdir().unwrap();
        let dirty = with(|group| group.status = (true, "?? x"));

        assert!(!git_clean(&claim(&dir, Some("feat")), &dirty));
        assert_eq!(*dirty.calls.borrow(), vec!["status --porcelain"]);

        let missing = FakeGit::clean();
        let gone = vec![Claim {
            worktree: dir.path().join("absent"),
            branch: Some("feat".to_owned()),
        }];

        assert!(git_clean(&gone, &missing));
        assert!(missing.calls.borrow().is_empty());
        assert!(git_clean(&[], &missing));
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
