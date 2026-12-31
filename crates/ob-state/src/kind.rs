//! How many problems a workspace has to fix.

use std::collections::BTreeSet;

use crate::progress::{
    Cell, LocalFacts, PrStatus, ProgressFacts, ProgressPr, Stage, failing_groups, raw_cells,
};

/// A claimed PR, with what only the problem count reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemPr {
    pub repo: String,
    pub pr: ProgressPr,
    /// It conflicts, also when failing checks give it another status.
    pub conflicting: bool,
    /// Failing checks on its head.
    pub failing: u32,
    /// Unresolved threads from review bots; those from people are on `pr`.
    pub bot_threads: u32,
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

fn repo_of(key: &str) -> &str {
    key.split_once('\t').map_or("", |(repo, _)| repo)
}

/// Whether the progress bar's rules still show a local failure or finding, under every one of these PRs.
fn stands(base: &ProgressFacts, prs: &[&ProblemPr], stage: Stage) -> bool {
    let failed = |facts: &ProgressFacts| raw_cells(facts).get(stage.index()) == Some(&Cell::Failed);

    if prs.is_empty() {
        return failed(base);
    }

    prs.iter().all(|each| {
        failed(&ProgressFacts {
            pr: Some(each.pr.clone()),
            ..base.clone()
        })
    })
}

/// Failing checks, open local review findings, open threads and merge conflicts.
///
/// CI's failing checks stand in for the local ones, so one check failing in both places counts once. `base` is the work
/// apart from its PRs.
#[must_use]
pub fn problem_count(base: &ProgressFacts, prs: &[ProblemPr]) -> u32 {
    if base.merged {
        return 0;
    }
    let open: Vec<&ProblemPr> = prs
        .iter()
        .filter(|each| !matches!(each.pr.status, PrStatus::Merged | PrStatus::Closed))
        .collect();
    let remote = open.iter().fold(0_u32, |sum, each| {
        sum.saturating_add(each.failing)
            .saturating_add(each.pr.human_threads.unwrap_or(0))
            .saturating_add(each.bot_threads)
            .saturating_add(u32::from(
                each.conflicting || each.pr.status == PrStatus::Conflict,
            ))
    });

    // a PR's CI stands in for, or clears, only the local failures of its own repo
    let repos: BTreeSet<&str> = base.local.checks.keys().map(|key| repo_of(key)).collect();
    let checks = repos.iter().fold(0_u32, |sum, repo| {
        let mine: Vec<&ProblemPr> = open
            .iter()
            .copied()
            .filter(|each| each.repo == *repo)
            .collect();
        let local = LocalFacts {
            checks: base
                .local
                .checks
                .iter()
                .filter(|(key, _)| repo_of(key) == *repo)
                .map(|(key, outcome)| (key.clone(), *outcome))
                .collect(),
            ..base.local.clone()
        };
        let own = ProgressFacts {
            local,
            ..base.clone()
        };
        let counts =
            mine.iter().all(|each| each.failing == 0) && stands(&own, &mine, Stage::CheckFix);

        if counts {
            sum.saturating_add(count(failing_groups(&own.local).len()))
        } else {
            sum
        }
    });
    let findings = match base.local.review {
        Some(review) if stands(base, &open, Stage::ReviewFix) => review
            .findings
            .saturating_sub(review.fixed.unwrap_or(0))
            .saturating_sub(review.skipped.unwrap_or(0)),
        _ => 0,
    };

    remote.saturating_add(checks).saturating_add(findings)
}
