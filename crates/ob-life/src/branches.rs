//! Which local branches of a repo nobody owns any more, and culling them (`overbridge branches prune`, and
//! the sweep after `rm`).
//!
//! The verdict is pure over what git and the forge said. A branch is culled only when its work is safe
//! elsewhere: the tip is the head of a merged or closed PR (a squash merge leaves no ancestry to see), or
//! every commit is on a remote branch. A claimed branch, a stack layer, a checked-out branch and the default
//! are never touched; one with unpushed commits no PR holds is kept and reported.

use std::collections::HashSet;

use crate::cleanup_rounds::ReadError;
use crate::cleanup_scan::PrState;

/// A local branch and the commit it points at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Local {
    pub(crate) name: String,
    pub(crate) tip: String,
}

/// A PR as the forge lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pr {
    pub(crate) head: String,
    /// The commit the PR's head branch ended on.
    pub(crate) oid: String,
    pub(crate) state: PrState,
}

/// Why a branch goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Cull {
    Merged,
    Closed,
    /// No PR says so, but every commit is on a remote branch.
    Pushed,
}

/// Why a branch stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Claimed by a workspace, a layer of its stack, checked out, or the default branch.
    Active,
    OpenPr,
    /// This many commits are on no remote branch and in no merged or closed PR.
    Unique(u32),
    /// Git could not say.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fate {
    Cull(Cull),
    Keep(Keep),
}

/// What a repo's branches are read from and deleted through.
pub(crate) trait RepoGit {
    fn locals(&self) -> Result<Vec<Local>, ReadError>;
    /// The PRs headed by these branches; one that cannot be read has none, which only ever keeps more branches.
    /// With `reuse`, a finished PR read earlier for the same tip may answer; never pass it before a delete.
    fn prs(&self, branches: &[Local], reuse: bool) -> Vec<Pr>;
    /// Claimed, claimed-stack, checked-out and default branches, which must stay.
    ///
    /// # Errors
    /// Why it cannot be told: nothing is culled then.
    fn protected(&self) -> Result<HashSet<String>, ReadError>;
    /// Commits of `branch` that no remote branch has; `None` when git cannot tell.
    fn unique(&self, branch: &str) -> Option<u32>;
    /// Delete the local branch, never force past a tip that moved since it was read.
    fn delete(&self, local: &Local) -> Result<(), ReadError>;
}

/// The verdict on one branch. `unique` is asked only when the PRs do not settle it.
pub(crate) fn judge(
    local: &Local,
    prs: &[Pr],
    protected: &HashSet<String>,
    unique: impl FnOnce() -> Option<u32>,
) -> Fate {
    if protected.contains(&local.name) {
        return Fate::Keep(Keep::Active);
    }
    let own: Vec<&Pr> = prs.iter().filter(|pr| pr.head == local.name).collect();

    if own.iter().any(|pr| pr.state == PrState::Open) {
        return Fate::Keep(Keep::OpenPr);
    }

    if let Some(done) = own.iter().find(|pr| pr.oid == local.tip) {
        return Fate::Cull(if done.state == PrState::Merged {
            Cull::Merged
        } else {
            Cull::Closed
        });
    }

    match unique() {
        Some(0) => Fate::Cull(Cull::Pushed),
        Some(count) => Fate::Keep(Keep::Unique(count)),
        None => Fate::Keep(Keep::Unknown),
    }
}

/// What one repo's pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Report {
    pub(crate) culled: Vec<(Local, Cull)>,
    pub(crate) kept: Vec<(Local, Keep)>,
    pub(crate) failed: Vec<(String, ReadError)>,
}

/// Judge every local branch of `git` (only those in `only` when given) and delete the culled ones unless `dry_run`.
///
/// # Errors
/// The branches or the ones to keep could not be read.
pub(crate) fn prune(
    git: &dyn RepoGit,
    only: Option<&[String]>,
    dry_run: bool,
) -> Result<Report, ReadError> {
    let locals: Vec<Local> = git
        .locals()?
        .into_iter()
        .filter(|local| only.is_none_or(|names| names.contains(&local.name)))
        .collect();
    let protected = git.protected()?;
    let asked: Vec<Local> = locals
        .iter()
        .filter(|local| !protected.contains(&local.name))
        .cloned()
        .collect();
    let prs = git.prs(&asked, dry_run);
    let mut report = Report::default();

    for local in locals {
        match judge(&local, &prs, &protected, || git.unique(&local.name)) {
            Fate::Keep(why) => report.kept.push((local, why)),
            Fate::Cull(why) => match if dry_run { Ok(()) } else { git.delete(&local) } {
                Ok(()) => report.culled.push((local, why)),
                Err(fault) => report.failed.push((local.name, fault)),
            },
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;

    use super::*;

    #[derive(Default)]
    struct Fake {
        locals: Vec<(&'static str, &'static str, Option<u32>)>,
        prs: Vec<(&'static str, &'static str, PrState)>,
        protected: Vec<&'static str>,
        deleted: RefCell<Vec<String>>,
    }

    impl RepoGit for Fake {
        fn locals(&self) -> Result<Vec<Local>, ReadError> {
            Ok(self
                .locals
                .iter()
                .map(|(name, tip, _)| Local {
                    name: (*name).to_owned(),
                    tip: (*tip).to_owned(),
                })
                .collect())
        }

        fn prs(&self, _: &[Local], _: bool) -> Vec<Pr> {
            self.prs
                .iter()
                .map(|(head, oid, state)| Pr {
                    head: (*head).to_owned(),
                    oid: (*oid).to_owned(),
                    state: *state,
                })
                .collect()
        }

        fn protected(&self) -> Result<HashSet<String>, ReadError> {
            Ok(self
                .protected
                .iter()
                .map(|name| (*name).to_owned())
                .collect())
        }

        fn unique(&self, branch: &str) -> Option<u32> {
            self.locals
                .iter()
                .find(|(name, _, _)| *name == branch)
                .and_then(|(_, _, count)| *count)
        }

        fn delete(&self, local: &Local) -> Result<(), ReadError> {
            self.deleted.borrow_mut().push(local.name.clone());

            Ok(())
        }
    }

    fn names(report: &Report) -> (Vec<&str>, Vec<(&str, Keep)>) {
        (
            report
                .culled
                .iter()
                .map(|(local, _)| local.name.as_str())
                .collect(),
            report
                .kept
                .iter()
                .map(|(local, why)| (local.name.as_str(), *why))
                .collect(),
        )
    }

    #[test]
    fn a_squash_merged_branch_goes_though_git_sees_unique_commits() {
        let git = Fake {
            locals: vec![("feat/a", "c1", Some(3))],
            prs: vec![("feat/a", "c1", PrState::Merged)],
            ..Fake::default()
        };
        let report = prune(&git, None, false).expect("pruned");

        assert_eq!(
            (names(&report), git.deleted.take()),
            ((vec!["feat/a"], vec![]), vec!["feat/a".to_owned()])
        );
        assert_eq!(report.culled[0].1, Cull::Merged);
    }

    #[test]
    fn what_a_workspace_holds_stays_even_when_its_pr_merged() {
        let git = Fake {
            locals: vec![("task/w1", "c1", Some(0)), ("feat/layer", "c2", Some(0))],
            prs: vec![("task/w1", "c1", PrState::Merged)],
            protected: vec!["task/w1", "feat/layer"],
            ..Fake::default()
        };
        let report = prune(&git, None, false).expect("pruned");

        assert_eq!(
            (names(&report).1, git.deleted.take()),
            (
                vec![("task/w1", Keep::Active), ("feat/layer", Keep::Active)],
                vec![]
            )
        );
    }

    #[test]
    fn unpushed_work_no_pr_holds_is_kept_and_reported() {
        let git = Fake {
            locals: vec![
                ("wip", "c1", Some(2)),
                ("moved", "c9", Some(1)),
                ("blind", "c4", None),
            ],
            prs: vec![("moved", "c5", PrState::Merged)],
            ..Fake::default()
        };
        let report = prune(&git, None, false).expect("pruned");

        assert_eq!(
            (names(&report).1, git.deleted.take()),
            (
                vec![
                    ("wip", Keep::Unique(2)),
                    ("moved", Keep::Unique(1)),
                    ("blind", Keep::Unknown)
                ],
                vec![]
            )
        );
    }

    #[test]
    fn an_interrupted_rm_leaves_pushed_branches_that_go() {
        let git = Fake {
            locals: vec![
                ("task/gone", "c1", Some(0)),
                ("fix/closed", "c2", Some(4)),
                ("feat/open", "c3", Some(0)),
            ],
            prs: vec![
                ("fix/closed", "c2", PrState::Closed),
                ("feat/open", "c3", PrState::Open),
            ],
            ..Fake::default()
        };
        let report = prune(&git, None, false).expect("pruned");

        assert_eq!(
            (names(&report), report.culled[0].1, report.culled[1].1),
            (
                (
                    vec!["task/gone", "fix/closed"],
                    vec![("feat/open", Keep::OpenPr)]
                ),
                Cull::Pushed,
                Cull::Closed
            )
        );
    }

    #[test]
    fn a_dry_run_and_an_only_list_delete_nothing_they_were_not_asked_to() {
        let git = Fake {
            locals: vec![("a", "c1", Some(0)), ("b", "c2", Some(0))],
            ..Fake::default()
        };
        let dry = prune(&git, None, true).expect("dry");
        let some = prune(&git, Some(&["b".to_owned()]), false).expect("some");

        assert_eq!(
            (dry.culled.len(), some.culled.len(), git.deleted.take()),
            (2, 1, vec!["b".to_owned()])
        );
    }
}
