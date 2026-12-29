//! What a check command does, and how many problems a workspace has to fix.

use std::collections::BTreeSet;

use crate::progress::{
    Cell, PrStatus, ProgressFacts, ProgressPr, Stage, check_family, failing_groups,
    is_check_runner, raw_cells,
};

/// What a check does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CheckKind {
    Lint,
    Types,
    Format,
    Test,
    Build,
    Other,
}

/// A tool or a task name that says its kind by itself.
const fn named(name: &str) -> Option<CheckKind> {
    match name.as_bytes() {
        b"lint" | b"eslint" | b"clippy" | b"vet" | b"stylelint" | b"shellcheck" => {
            Some(CheckKind::Lint)
        }
        b"tsc" | b"tsgo" | b"mypy" | b"pyright" | b"typecheck" | b"type-check" | b"type_check"
        | b"types" => Some(CheckKind::Types),
        b"fmt" | b"format" | b"prettier" | b"rustfmt" => Some(CheckKind::Format),
        b"test" | b"tests" | b"vitest" | b"jest" | b"pytest" | b"nextest" | b"e2e" => {
            Some(CheckKind::Test)
        }
        b"build" | b"compile" => Some(CheckKind::Build),
        _ => None,
    }
}

/// The kind of a task such as `test:unit` or `rs-clippy`: the whole name, else its first part that says one.
fn task_kind(task: &str) -> Option<CheckKind> {
    named(task).or_else(|| task.split([':', '-', '_']).find_map(named))
}

/// The kind of a check command. A command that runs tasks of several kinds is `Other`.
#[must_use]
pub fn check_kind(command: &str) -> CheckKind {
    let family = check_family(command);
    let mut words = family.split_whitespace();
    let Some(tool) = words.next().and_then(|word| word.rsplit('/').next()) else {
        return CheckKind::Other;
    };
    if let Some(kind) = named(tool) {
        return kind;
    }
    if !is_check_runner(tool) {
        return CheckKind::Other;
    }
    let kinds: BTreeSet<CheckKind> = words
        .filter_map(|verb| match (tool, verb) {
            ("cargo", "check") => Some(CheckKind::Types),
            ("ruff", "check") => Some(CheckKind::Lint),
            _ => task_kind(verb),
        })
        .collect();

    match (kinds.first(), kinds.len()) {
        (Some(kind), 1) => *kind,
        _ => CheckKind::Other,
    }
}

/// A claimed PR, with what only the problem count reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProblemPr {
    pub pr: ProgressPr,
    /// Failing checks on its head.
    pub failing: u32,
    /// Unresolved threads from review bots; those from people are on `pr`.
    pub bot_threads: u32,
}

fn count(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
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
            .saturating_add(u32::from(each.pr.status == PrStatus::Conflict))
    });

    // the progress bar's rules say whether a local failure or finding still stands, under every open PR
    let views: Vec<Vec<Cell>> = if open.is_empty() {
        vec![raw_cells(base)]
    } else {
        open.iter()
            .map(|each| {
                raw_cells(&ProgressFacts {
                    pr: Some(each.pr.clone()),
                    ..base.clone()
                })
            })
            .collect()
    };
    let stands = |stage: Stage| {
        views
            .iter()
            .all(|cells| cells.get(stage.index()) == Some(&Cell::Failed))
    };

    let checks = if open.iter().all(|each| each.failing == 0) && stands(Stage::CheckFix) {
        count(failing_groups(&base.local).len())
    } else {
        0
    };
    let findings = match base.local.review {
        Some(review) if stands(Stage::ReviewFix) => review
            .findings
            .saturating_sub(review.fixed.unwrap_or(0))
            .saturating_sub(review.skipped.unwrap_or(0)),
        _ => 0,
    };

    remote.saturating_add(checks).saturating_add(findings)
}
