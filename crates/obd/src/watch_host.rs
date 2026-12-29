//! What the watch tick reads from the host for one workspace.
//!
//! That is whether every claimed worktree holds nothing unsaved (`git_clean`), and the multiplexer
//! facts (`MuxFacts`: `in_session`, `focused`, `has_agent_pane`). Git runs through `ob_mux::Exec`,
//! so tests see the command lines without a repo.

use std::path::{Path, PathBuf};
use std::time::Duration;

use ob_mux::{Exec, Mux, MuxPane, exec};
use ob_pty::supervise::read_launcher;
use serde_json::Value;

use crate::mux_run::session_mux;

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

/// The git CLI with a time limit per call, as `git -C <wt> <args>`.
#[must_use]
pub(crate) const fn system_git() -> exec::System {
    exec::System {
        timeout: GIT_TIMEOUT,
    }
}

/// Run git: stdout trimmed, and whether git succeeded.
fn git(exec: &dyn Exec, wt: &Path, args: &[&str]) -> (bool, String) {
    let cmd: Vec<String> = ["git", "-C"]
        .into_iter()
        .chain(std::iter::once(wt.to_string_lossy().as_ref()))
        .chain(args.iter().copied())
        .map(str::to_owned)
        .collect();
    let exec::Outcome { ok, stdout, .. } = exec.run(&cmd);

    (ok, stdout.trim().to_owned())
}

/// `git.isDirty`: any porcelain output. A failed git prints nothing, so it reads as clean, as in TS.
fn is_dirty(exec: &dyn Exec, wt: &Path) -> bool {
    wt.exists() && !git(exec, wt, &["status", "--porcelain"]).1.is_empty()
}

/// `git.hasUnpushed`: HEAD holds commits no remote branch has; a git error counts as unpushed.
fn has_unpushed(exec: &dyn Exec, wt: &Path) -> bool {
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
fn current_branch(exec: &dyn Exec, wt: &Path) -> Option<String> {
    let name = git(exec, wt, &["branch", "--show-current"]).1;

    (wt.exists() && !name.is_empty()).then_some(name)
}

/// `git.hasStash`: a stash was made on the claimed branch or the checked-out one; a git error counts as a stash.
fn has_stash(exec: &dyn Exec, wt: &Path, branch: Option<&str>) -> bool {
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
pub(crate) fn git_clean(claims: &[Claim], exec: &dyn Exec) -> bool {
    claims.iter().all(|ch| {
        !is_dirty(exec, &ch.worktree)
            && !has_unpushed(exec, &ch.worktree)
            && !has_stash(exec, &ch.worktree, ch.branch.as_deref())
    })
}

/// The multiplexer as one tick sees it: tabs and panes are read only inside a session, as in `watchFacts`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct MuxFacts {
    pub in_session: bool,
    /// No tmux is installed, so agents run in obd's sessions.
    pub headless: bool,
    /// The focused tab; none outside a session or when the multiplexer cannot say.
    pub focused: Option<String>,
    pub tabs: Vec<String>,
    pub panes: Vec<MuxPane>,
}

impl MuxFacts {
    /// Whether `ws` has an agent up: its pane, or with no tmux a live supervisor.
    pub(crate) fn agent_up(&self, meta: &Path, ws: &str, alive: &dyn Fn(u32) -> bool) -> bool {
        if self.headless {
            return read_launcher(meta, ws).is_some_and(|launcher| alive(launcher.pid));
        }

        self.has_agent_pane(ws)
    }

    /// True outside a session, where panes cannot be read; else `ws` has a tab with a live
    /// `<ws> · claude` pane.
    #[must_use]
    pub(crate) fn has_agent_pane(&self, ws: &str) -> bool {
        let title = format!("{ws} · claude");

        !self.in_session
            || (self.tabs.iter().any(|ticket| ticket == ws)
                && self
                    .panes
                    .iter()
                    .any(|pred| !pred.exited && pred.tab == ws && pred.title == title))
    }
}

/// Read the facts from `mux`.
#[must_use]
pub(crate) fn mux_facts(mux: &dyn Mux) -> MuxFacts {
    if !mux.in_session() {
        return MuxFacts::default();
    }

    MuxFacts {
        in_session: true,
        headless: false,
        focused: mux.current_tab(),
        tabs: mux.tabs(),
        panes: mux.list_panes(),
    }
}

/// The facts of the session recorded under `meta`; outside any session when none is.
#[must_use]
pub(crate) fn live_mux_facts(meta: &Path) -> MuxFacts {
    // from the next major release tmux is never used, so it counts as not installed
    let installed = !ob_proc::next_major()
        && ob_launch::on_path("tmux", &|name| std::env::var(name).ok()).is_some();

    facts_of_machine(
        installed,
        || ob_fs::gui_focus::shown(meta).flatten(),
        || session_mux(meta).map(|mux| mux_facts(&mux)),
    )
}

/// With no tmux a recorded session is stale, so it is not read, and the workspace in view is the window's.
fn facts_of_machine(
    installed: bool,
    shown: impl FnOnce() -> Option<String>,
    session: impl FnOnce() -> Option<MuxFacts>,
) -> MuxFacts {
    if installed {
        return session().unwrap_or_default();
    }

    MuxFacts {
        headless: true,
        focused: shown(),
        ..MuxFacts::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ob_mux::tmux;
    use pretty_assertions::assert_eq;
    use serde_json::json;
    use std::collections::BTreeMap;

    /// Answers each git call by its subcommand, and logs the calls.
    struct FakeGit {
        status: exec::Outcome,
        rev_list: exec::Outcome,
        stash: exec::Outcome,
        branch: exec::Outcome,
        calls: std::cell::RefCell<Vec<String>>,
    }

    impl FakeGit {
        fn clean() -> Self {
            Self {
                status: exec::Outcome::success(""),
                rev_list: exec::Outcome::success("0\n"),
                stash: exec::Outcome::success(""),
                branch: exec::Outcome::success("feat\n"),
                calls: std::cell::RefCell::default(),
            }
        }
    }

    impl Exec for FakeGit {
        fn run(&self, cmd: &[String]) -> exec::Outcome {
            self.calls.borrow_mut().push(cmd[3..].join(" "));
            match cmd[3].as_str() {
                "status" => self.status.clone(),
                "rev-list" => self.rev_list.clone(),
                "stash" => self.stash.clone(),
                "branch" => self.branch.clone(),
                other => panic!("unexpected git {other}"),
            }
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
                with(|group| group.status = exec::Outcome::success(" M a\n")),
                Some("feat"),
                false,
            ),
            (
                "failed status reads clean",
                with(|group| group.status = exec::Outcome::failure("boom")),
                Some("feat"),
                true,
            ),
            (
                "unpushed commits",
                with(|group| group.rev_list = exec::Outcome::success("2")),
                Some("feat"),
                false,
            ),
            (
                "failed rev-list is unpushed",
                with(|group| group.rev_list = exec::Outcome::failure("")),
                Some("feat"),
                false,
            ),
            (
                "stash on the claimed branch",
                with(|group| group.stash = exec::Outcome::success("On feat: wip\n")),
                Some("feat"),
                false,
            ),
            (
                "WIP stash on the checked-out branch",
                with(|group| {
                    group.stash = exec::Outcome::success("WIP on other: abc msg\n");
                    group.branch = exec::Outcome::success("other\n");
                }),
                Some("feat"),
                false,
            ),
            (
                "stash on another branch",
                with(|group| {
                    group.stash = exec::Outcome::success("On other: wip\nWIP on main: x\n");
                }),
                Some("feat"),
                true,
            ),
            (
                "branch prefix is not a match",
                with(|group| group.stash = exec::Outcome::success("On feature: wip\n")),
                Some("feat"),
                true,
            ),
            (
                "failed stash list counts as a stash",
                with(|group| group.stash = exec::Outcome::failure("")),
                Some("feat"),
                false,
            ),
            (
                "detached head reads as (no branch)",
                with(|group| {
                    group.branch = exec::Outcome::success("");
                    group.stash = exec::Outcome::success("On (no branch): x\n");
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
        let dirty = with(|group| group.status = exec::Outcome::success("?? x"));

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

    struct FakeTmux(Vec<(&'static str, exec::Outcome)>);

    impl Exec for &FakeTmux {
        fn run(&self, cmd: &[String]) -> exec::Outcome {
            self.0.iter().find(|(sub, _)| cmd[1] == *sub).map_or_else(
                || exec::Outcome::failure("no answer"),
                |(_, result)| result.clone(),
            )
        }
    }

    fn tmux(fake: &FakeTmux, in_session: bool) -> tmux::Client<&FakeTmux> {
        tmux::Client::new(
            fake,
            tmux::Options {
                session: "ob".to_owned(),
                in_session,
                ..tmux::Options::default()
            },
        )
    }

    fn session() -> FakeTmux {
        FakeTmux(vec![
            (
                "list-windows",
                exec::Outcome::success("@1|||a|||0\n@2|||b|||1\n@3|||c|||0\n"),
            ),
            ("display-message", exec::Outcome::success("b\n")),
            (
                "list-panes",
                exec::Outcome::success(
                    "%1|||a|||a · claude|||0\n%2|||b|||b · claude|||1\n%3|||b|||b · terminal|||0\n%4|||a|||other · claude|||0\n",
                ),
            ),
        ])
    }

    #[test]
    fn agent_pane_needs_a_tab_and_a_live_titled_pane() {
        let facts = mux_facts(&tmux(&session(), true));

        assert_eq!(facts.focused.as_deref(), Some("b"));
        let got: Vec<_> = ["a", "b", "c", "gone"]
            .iter()
            .map(|ws| facts.has_agent_pane(ws))
            .collect();
        // a: live claude pane; b: its claude pane exited; c: tab with no pane; gone: no tab
        assert_eq!(got, vec![true, false, false, false]);
    }

    #[test]
    fn outside_a_session_every_workspace_has_a_pane_and_nothing_is_read() {
        let fake = session();
        let facts = mux_facts(&tmux(&fake, false));

        assert_eq!(facts, MuxFacts::default());
        assert!(facts.has_agent_pane("anything"));
    }

    #[test]
    fn a_machine_with_no_tmux_ignores_a_recorded_session() {
        let recorded = || {
            Some(MuxFacts {
                in_session: true,
                ..MuxFacts::default()
            })
        };
        let read = |installed| {
            let facts = facts_of_machine(installed, || Some("w1".to_owned()), recorded);
            (facts.in_session, facts.headless, facts.focused)
        };

        assert_eq!(
            [read(true), read(false)],
            [(true, false, None), (false, true, Some("w1".to_owned()))]
        );
    }

    #[test]
    fn no_recorded_session_reads_as_outside() {
        let dir = tempfile::tempdir().unwrap();

        assert_eq!(live_mux_facts(dir.path()).tabs, Vec::<String>::new());
    }
}
