//! `overbridge branches prune --remote`: finds and deletes remote branches left over by merged PRs.
//!
//! A squash merge leaves the branch ahead of the default, so only the PR says it is done. A branch goes only when a merged PR's head commit is
//! the tip, no PR of it is open, no workspace holds it, it is not the default or protected, no keep pattern names it and the merge is older than
//! the grace period. A branch with no PR, only a closed one or commits after the merge is reported and kept. The tip is read again right before
//! each batch, so a PR reopened or a push in between stops the deletion.

use std::collections::{HashMap, HashSet};

use ob_glob::wildcard;

use crate::cleanup_rounds::ReadError;
use crate::cleanup_scan::PrState;

/// How many branches are re-read and deleted before the pause.
pub(crate) const BATCH: usize = 20;

/// A PR whose head is the branch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemotePr {
    pub(crate) state: PrState,
    /// The commit the PR's head branch ended on.
    pub(crate) oid: String,
    /// When it merged (for a merged PR), in epoch ms.
    pub(crate) merged_ms: Option<u64>,
}

/// A branch on the remote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RemoteBranch {
    pub(crate) name: String,
    pub(crate) tip: String,
    pub(crate) prs: Vec<RemotePr>,
    /// The forge has more PRs of this head than were read, so an open one may be missing.
    pub(crate) more_prs: bool,
}

/// Why a branch stays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hold {
    /// A workspace claims it, it is a stack layer, checked out, or the default branch.
    Held,
    /// A protection rule or keep pattern names it.
    Pattern,
    OpenPr,
    /// No PR names it as its head: a person decides.
    NoPr,
    /// Its PRs were closed without merging: a person decides.
    Closed,
    /// A PR merged but the branch has other commits now.
    Moved,
    /// Merged less than the grace period ago.
    Young,
    /// The merge time is unknown, or the branch changed between the read and the delete.
    Unsure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    Delete,
    Keep(Hold),
}

/// What decides a branch besides its PRs.
pub(crate) struct Policy<'policy> {
    pub(crate) held: &'policy HashSet<String>,
    pub(crate) patterns: &'policy [String],
    pub(crate) grace_ms: u64,
    pub(crate) now_ms: u64,
}

pub(crate) fn judge(branch: &RemoteBranch, policy: &Policy<'_>) -> Verdict {
    if policy.held.contains(&branch.name) {
        return Verdict::Keep(Hold::Held);
    }

    if policy
        .patterns
        .iter()
        .any(|pattern| wildcard(pattern, &branch.name))
    {
        return Verdict::Keep(Hold::Pattern);
    }

    if branch.prs.iter().any(|pr| pr.state == PrState::Open) {
        return Verdict::Keep(Hold::OpenPr);
    }

    if branch.more_prs {
        return Verdict::Keep(Hold::Unsure);
    }
    let merged: Vec<&RemotePr> = branch
        .prs
        .iter()
        .filter(|pr| pr.state == PrState::Merged)
        .collect();

    if branch.prs.is_empty() {
        return Verdict::Keep(Hold::NoPr);
    }

    if merged.is_empty() {
        return Verdict::Keep(Hold::Closed);
    }
    let Some(done) = merged.iter().find(|pr| pr.oid == branch.tip) else {
        return Verdict::Keep(Hold::Moved);
    };

    match done.merged_ms {
        Some(at) if at.saturating_add(policy.grace_ms) <= policy.now_ms => Verdict::Delete,
        Some(_) => Verdict::Keep(Hold::Young),
        None => Verdict::Keep(Hold::Unsure),
    }
}

/// What a repo's remote is read from and deleted through.
pub(crate) trait RemoteGit {
    /// Every branch with the PRs naming it as head, and the repo's branch-protection patterns.
    ///
    /// # Errors
    /// The forge could not be read: nothing is deleted then.
    fn branches(&self) -> Result<(Vec<RemoteBranch>, Vec<String>), ReadError>;
    /// The default branch and those a workspace holds, stack layers included.
    ///
    /// # Errors
    /// Why it cannot be told: nothing is deleted then.
    fn held(&self) -> Result<HashSet<String>, ReadError>;
    /// The named branches read again; one that is gone is missing from the answer.
    ///
    /// # Errors
    /// Why the forge could not be read: that batch is kept.
    fn reread(&self, names: &[String]) -> Result<HashMap<String, RemoteBranch>, ReadError>;
    /// Delete the branch only while it still is at `branch.tip`; never force.
    ///
    /// # Errors
    /// Why git refused (the tip moved, a protection rule).
    fn delete(&self, branch: &RemoteBranch) -> Result<(), ReadError>;
    /// Wait between two batches, to spare the API's rate limit.
    fn pause(&self);
}

/// What one repo's pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RemoteReport {
    /// The branches deleted (or, in a dry run, that would be), with the tip to restore them from.
    pub(crate) deleted: Vec<RemoteBranch>,
    pub(crate) kept: Vec<(RemoteBranch, Hold)>,
    pub(crate) failed: Vec<(String, ReadError)>,
}

/// Deletes the remote branches that qualify, unless `dry_run`.
///
/// # Errors
/// The branches, the protection rules or the held branches could not be read.
pub(crate) fn prune_remote(
    git: &dyn RemoteGit,
    keep: &[String],
    grace_ms: u64,
    now_ms: u64,
    dry_run: bool,
) -> Result<RemoteReport, ReadError> {
    let (branches, protection) = git.branches()?;
    let held = git.held()?;
    let patterns: Vec<String> = keep.iter().cloned().chain(protection).collect();
    let policy = Policy {
        held: &held,
        patterns: &patterns,
        grace_ms,
        now_ms,
    };
    let mut report = RemoteReport::default();
    let mut due = Vec::new();

    for branch in branches {
        match judge(&branch, &policy) {
            Verdict::Keep(why) => report.kept.push((branch, why)),
            Verdict::Delete => due.push(branch),
        }
    }

    if dry_run {
        report.deleted = due;

        return Ok(report);
    }

    for (index, batch) in due.chunks(BATCH).enumerate() {
        if index > 0 {
            git.pause();
        }
        let names: Vec<String> = batch.iter().map(|branch| branch.name.clone()).collect();
        let fresh = match git.reread(&names) {
            Ok(fresh) => fresh,
            Err(fault) => {
                report
                    .failed
                    .extend(names.into_iter().map(|name| (name, fault.clone())));

                continue;
            }
        };

        for branch in batch {
            let Some(now) = fresh.get(&branch.name) else {
                continue;
            };

            match judge(now, &policy) {
                Verdict::Keep(why) => report.kept.push((now.clone(), why)),
                Verdict::Delete if now.tip != branch.tip => {
                    report.kept.push((now.clone(), Hold::Unsure));
                }
                Verdict::Delete => match git.delete(branch) {
                    Ok(()) => report.deleted.push(branch.clone()),
                    Err(fault) => report.failed.push((branch.name.clone(), fault)),
                },
            }
        }
    }

    Ok(report)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    const DAY: u64 = 86_400_000;
    const NOW: u64 = 100 * DAY;

    fn pr(state: PrState, oid: &str, merged_days_ago: Option<u64>) -> RemotePr {
        RemotePr {
            state,
            oid: oid.to_owned(),
            merged_ms: merged_days_ago.map(|days| NOW.saturating_sub(days.saturating_mul(DAY))),
        }
    }

    fn branch(name: &str, tip: &str, prs: Vec<RemotePr>) -> RemoteBranch {
        RemoteBranch {
            name: name.to_owned(),
            tip: tip.to_owned(),
            prs,
            more_prs: false,
        }
    }

    fn merged(name: &str, tip: &str, days: u64) -> RemoteBranch {
        branch(name, tip, vec![pr(PrState::Merged, tip, Some(days))])
    }

    #[derive(Default)]
    struct Fake {
        branches: Vec<RemoteBranch>,
        /// What the second read sees, by name, when it differs.
        later: HashMap<String, RemoteBranch>,
        held: Vec<&'static str>,
        protection: Vec<&'static str>,
        deleted: RefCell<Vec<String>>,
        pauses: RefCell<Vec<()>>,
    }

    impl RemoteGit for Fake {
        fn branches(&self) -> Result<(Vec<RemoteBranch>, Vec<String>), ReadError> {
            Ok((
                self.branches.clone(),
                self.protection
                    .iter()
                    .map(|text| (*text).to_owned())
                    .collect(),
            ))
        }

        fn held(&self) -> Result<HashSet<String>, ReadError> {
            Ok(self.held.iter().map(|text| (*text).to_owned()).collect())
        }

        fn reread(&self, names: &[String]) -> Result<HashMap<String, RemoteBranch>, ReadError> {
            Ok(names
                .iter()
                .filter_map(|name| {
                    self.later
                        .get(name)
                        .or_else(|| self.branches.iter().find(|one| &one.name == name))
                        .map(|found| (name.clone(), found.clone()))
                })
                .collect())
        }

        fn delete(&self, branch: &RemoteBranch) -> Result<(), ReadError> {
            self.deleted.borrow_mut().push(branch.name.clone());

            Ok(())
        }

        fn pause(&self) {
            self.pauses.borrow_mut().push(());
        }
    }

    fn run(git: &Fake, dry_run: bool) -> RemoteReport {
        prune_remote(git, &["keep/*".to_owned()], 7 * DAY, NOW, dry_run).expect("pruned")
    }

    #[rstest]
    #[case::merged_tip_equal(merged("feat/a", "c1", 30), Verdict::Delete)]
    #[case::dependabot_same_rule(merged("dependabot/npm/x", "c1", 30), Verdict::Delete)]
    #[case::merged_then_more_commits(merged("feat/a", "c2", 30).with_pr_oid("c1"), Verdict::Keep(Hold::Moved))]
    #[case::young(merged("feat/a", "c1", 1), Verdict::Keep(Hold::Young))]
    #[case::no_pr(branch("feat/a", "c1", vec![]), Verdict::Keep(Hold::NoPr))]
    #[case::closed(branch("feat/a", "c1", vec![pr(PrState::Closed, "c1", None)]), Verdict::Keep(Hold::Closed))]
    #[case::open_beats_merged(
        branch("feat/a", "c1", vec![pr(PrState::Merged, "c1", Some(30)), pr(PrState::Open, "c1", None)]),
        Verdict::Keep(Hold::OpenPr)
    )]
    #[case::keep_pattern(merged("keep/a", "c1", 30), Verdict::Keep(Hold::Pattern))]
    #[case::protected_pattern(merged("release/1", "c1", 30), Verdict::Keep(Hold::Pattern))]
    #[case::workspace_held(merged("task/w", "c1", 30), Verdict::Keep(Hold::Held))]
    #[case::stack_layer_held(merged("feat/layer", "c1", 30), Verdict::Keep(Hold::Held))]
    #[case::default_held(merged("main", "c1", 30), Verdict::Keep(Hold::Held))]
    #[case::merge_time_unknown(branch("feat/a", "c1", vec![pr(PrState::Merged, "c1", None)]), Verdict::Keep(Hold::Unsure))]
    fn the_verdict(#[case] one: RemoteBranch, #[case] want: Verdict) {
        let held: HashSet<String> = ["task/w", "feat/layer", "main"]
            .map(str::to_owned)
            .into_iter()
            .collect();
        let patterns = vec!["keep/*".to_owned(), "release/*".to_owned()];
        let policy = Policy {
            held: &held,
            patterns: &patterns,
            grace_ms: 7 * DAY,
            now_ms: NOW,
        };

        assert_eq!(judge(&one, &policy), want);
    }

    impl RemoteBranch {
        fn with_pr_oid(mut self, oid: &str) -> Self {
            for one in &mut self.prs {
                oid.clone_into(&mut one.oid);
            }

            self
        }
    }

    #[rstest]
    #[case("feat/*", "feat/a/b", true)]
    #[case("a*c*e", "abcde", true)]
    #[case("a*c", "abd", false)]
    #[case("main", "main2", false)]
    #[case("main", "main", true)]
    #[case("", "", true)]
    #[case("", "a", false)]
    #[case("*", "", true)]
    #[case("**/x", "x", false)]
    #[case("**/x", "a/b/x", true)]
    #[case("a/**", "a", false)]
    #[case("a/**/b", "a/b", false)]
    #[case("a/**/b", "a/c/d/b", true)]
    #[case("a?c", "abc", false)]
    #[case("a?c", "a?c", true)]
    #[case("[ab]", "a", false)]
    #[case("[ab]*", "[ab]c", true)]
    #[case("{a,b}", "a", false)]
    #[case("{a,b}", "{a,b}", true)]
    #[case("x{*", "x{y", true)]
    #[case("a\\*", "a\\b", true)]
    #[case("Main", "main", false)]
    #[case("a*a", "a", false)]
    #[case("*é*", "café/x", true)]
    fn globs(#[case] pattern: &str, #[case] text: &str, #[case] want: bool) {
        assert_eq!(wildcard(pattern, text), want);
    }

    #[test]
    fn a_dry_run_lists_and_deletes_nothing() {
        let git = Fake {
            branches: vec![merged("feat/a", "c1", 30)],
            ..Fake::default()
        };
        let report = run(&git, true);

        assert_eq!(
            (report.deleted.len(), git.deleted.take()),
            (1, Vec::<String>::new())
        );
    }

    #[test]
    fn a_branch_with_unread_prs_is_kept() {
        let mut one = merged("feat/a", "c1", 30);

        one.more_prs = true;
        let git = Fake {
            branches: vec![one],
            ..Fake::default()
        };
        let report = run(&git, false);

        assert_eq!(
            (git.deleted.take(), report.kept[0].1),
            (Vec::<String>::new(), Hold::Unsure)
        );
    }

    #[test]
    fn a_pr_reopened_after_the_read_stops_the_delete() {
        let mut git = Fake {
            branches: vec![merged("feat/a", "c1", 30), merged("feat/b", "c2", 30)],
            ..Fake::default()
        };

        git.later.insert(
            "feat/a".to_owned(),
            branch("feat/a", "c1", vec![pr(PrState::Open, "c1", None)]),
        );
        let report = run(&git, false);

        assert_eq!(
            (
                git.deleted.take(),
                report
                    .kept
                    .iter()
                    .map(|(one, why)| (one.name.as_str(), *why))
                    .collect::<Vec<_>>()
            ),
            (vec!["feat/b".to_owned()], vec![("feat/a", Hold::OpenPr)])
        );
    }

    #[test]
    fn a_push_after_the_read_stops_the_delete() {
        let mut git = Fake {
            branches: vec![merged("feat/a", "c1", 30)],
            ..Fake::default()
        };

        git.later.insert(
            "feat/a".to_owned(),
            branch("feat/a", "c9", vec![pr(PrState::Merged, "c9", Some(30))]),
        );
        let report = run(&git, false);

        assert_eq!(
            (git.deleted.take(), report.kept[0].1),
            (Vec::<String>::new(), Hold::Unsure)
        );
    }

    #[test]
    fn a_second_run_after_the_deletes_finds_nothing_to_do() {
        let git = Fake::default();
        let report = run(&git, false);

        assert_eq!(
            (report, git.deleted.take()),
            (RemoteReport::default(), Vec::<String>::new())
        );
    }

    #[test]
    fn batches_pause_between_each_other() {
        let git = Fake {
            branches: (0..45)
                .map(|number| merged(&format!("feat/{number}"), "c1", 30))
                .collect(),
            ..Fake::default()
        };
        let report = run(&git, false);

        assert_eq!((report.deleted.len(), git.pauses.borrow().len()), (45, 2));
    }
}
