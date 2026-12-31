//! `CodeRabbit` is advisory: its running, failed or cancelled check never makes a PR pending or red.

use crate::reviewers::Bot;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    /// Queued or in progress.
    Running,
    Failed,
    /// Anything else.
    Passed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckFact<'text> {
    pub name: &'text str,
    pub outcome: CheckOutcome,
}

/// Whether a check or status is `CodeRabbit`'s.
#[must_use]
pub fn is_rabbit_check(name: &str) -> bool {
    Bot::CODE_RABBIT.matches(name)
}

/// GitHub's rollup state, recomputed without `CodeRabbit`'s checks when not yet green.
///
/// A rollup that is green, or has no `CodeRabbit` context, keeps GitHub's answer.
#[must_use]
pub fn ci_ignoring_rabbit(rollup: Option<&str>, facts: &[CheckFact<'_>]) -> &'static str {
    let github = match rollup {
        Some("SUCCESS") => "success",
        Some("FAILURE" | "ERROR") => "failure",
        Some("PENDING" | "EXPECTED") => "pending",
        _ => "none",
    };
    if github == "success"
        || github == "none"
        || !facts.iter().any(|fact| is_rabbit_check(fact.name))
    {
        return github;
    }
    let others: Vec<&CheckFact<'_>> = facts
        .iter()
        .filter(|fact| !is_rabbit_check(fact.name))
        .collect();
    // GitHub's rollup stays PENDING while anything runs, even beside a failure
    if others
        .iter()
        .any(|fact| fact.outcome == CheckOutcome::Running)
    {
        "pending"
    } else if others
        .iter()
        .any(|fact| fact.outcome == CheckOutcome::Failed)
    {
        "failure"
    } else if others.is_empty() {
        "none"
    } else {
        "success"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn fact(name: &str, outcome: CheckOutcome) -> CheckFact<'_> {
        CheckFact { name, outcome }
    }

    #[test]
    fn rabbit_never_decides_ci() {
        let rabbit_running = fact("CodeRabbit", CheckOutcome::Running);
        let rabbit_failed = fact("CodeRabbit", CheckOutcome::Failed);
        let build_ok = fact("build", CheckOutcome::Passed);
        let build_running = fact("build", CheckOutcome::Running);
        let build_failed = fact("build", CheckOutcome::Failed);
        let cases: [(Option<&str>, Vec<CheckFact<'_>>, &str); 8] = [
            (Some("PENDING"), vec![rabbit_running, build_ok], "success"),
            (
                Some("PENDING"),
                vec![rabbit_running, build_running],
                "pending",
            ),
            (Some("PENDING"), vec![rabbit_running], "none"),
            (Some("FAILURE"), vec![rabbit_failed, build_ok], "success"),
            (
                Some("FAILURE"),
                vec![rabbit_failed, build_failed],
                "failure",
            ),
            (Some("PENDING"), vec![build_running], "pending"),
            (Some("SUCCESS"), vec![rabbit_running], "success"),
            (None, vec![], "none"),
        ];
        for (rollup, facts, want) in cases {
            assert_eq!(
                ci_ignoring_rabbit(rollup, &facts),
                want,
                "{rollup:?} {facts:?}"
            );
        }
    }
}
