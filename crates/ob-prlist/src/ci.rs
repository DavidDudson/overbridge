//! An advisory bot's running, failed or cancelled check never makes a PR pending or red.

use crate::reviewers::Bots;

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

#[expect(
    clippy::multiple_inherent_impl,
    reason = "the CI rule lives with the check types it reads"
)]
impl Bots {
    /// GitHub's rollup state, recomputed without advisory bots' checks when not yet green.
    ///
    /// A rollup that is green, or has no such context, keeps GitHub's answer.
    #[must_use]
    pub fn ci_rollup(self, rollup: Option<&str>, facts: &[CheckFact<'_>]) -> &'static str {
        let github = match rollup {
            Some("SUCCESS") => "success",
            Some("FAILURE" | "ERROR") => "failure",
            Some("PENDING" | "EXPECTED") => "pending",
            _ => "none",
        };
        if github == "success"
            || github == "none"
            || !facts.iter().any(|fact| self.is_advisory(fact.name))
        {
            return github;
        }
        let others: Vec<&CheckFact<'_>> = facts
            .iter()
            .filter(|fact| !self.is_advisory(fact.name))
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reviewers::ReviewBot;
    use pretty_assertions::assert_eq;

    const BOTS: Bots = Bots(&[ReviewBot {
        id: "advisor",
        name: "Advisor",
        advisory: true,
        status: |_, _, _| None,
        classifier: None,
        requester: None,
    }]);

    fn fact(name: &str, outcome: CheckOutcome) -> CheckFact<'_> {
        CheckFact { name, outcome }
    }

    #[test]
    fn an_advisory_bot_never_decides_ci() {
        let advisor_running = fact("Advisor", CheckOutcome::Running);
        let advisor_failed = fact("Advisor", CheckOutcome::Failed);
        let build_ok = fact("build", CheckOutcome::Passed);
        let build_running = fact("build", CheckOutcome::Running);
        let build_failed = fact("build", CheckOutcome::Failed);
        let cases: [(Option<&str>, Vec<CheckFact<'_>>, &str); 8] = [
            (Some("PENDING"), vec![advisor_running, build_ok], "success"),
            (
                Some("PENDING"),
                vec![advisor_running, build_running],
                "pending",
            ),
            (Some("PENDING"), vec![advisor_running], "none"),
            (Some("FAILURE"), vec![advisor_failed, build_ok], "success"),
            (
                Some("FAILURE"),
                vec![advisor_failed, build_failed],
                "failure",
            ),
            (Some("PENDING"), vec![build_running], "pending"),
            (Some("SUCCESS"), vec![advisor_running], "success"),
            (None, vec![], "none"),
        ];
        for (rollup, facts, want) in cases {
            assert_eq!(BOTS.ci_rollup(rollup, &facts), want, "{rollup:?} {facts:?}");
        }
    }
}
