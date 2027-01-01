//! The Finished summary's card and folding sections: what each one says, and whether it starts open.

use ob_proto::gui::{
    FinishedCheck, FinishedDecision, FinishedFacts, FinishedLeft, FinishedSummary, StepStatus,
};
use ob_time::duration::brief_millis;

use crate::cost_words::money;
use crate::finished::{UNRECORDED, row_age};
use crate::finished_turns::TurnLog;

/// A folding section under the summary card, in the order drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum FinishedSection {
    Decisions,
    /// Follow-up tickets and open findings.
    Left,
    Diff,
    Cost,
    Checks,
    /// What became of each step.
    Steps,
    /// How the work went, turn by turn.
    Turns,
}

impl FinishedSection {
    pub const ALL: [Self; 7] = [
        Self::Decisions,
        Self::Left,
        Self::Diff,
        Self::Cost,
        Self::Checks,
        Self::Steps,
        Self::Turns,
    ];

    /// Whether `summary` has anything to show in it: an empty list of decisions or of what was left is not drawn.
    #[must_use]
    pub const fn shown(self, summary: &FinishedSummary) -> bool {
        match self {
            Self::Decisions => !summary.facts.decisions.is_empty(),
            Self::Left => !summary.facts.left.is_empty(),
            Self::Diff | Self::Cost | Self::Checks | Self::Steps | Self::Turns => true,
        }
    }

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Decisions => "Decisions",
            Self::Left => "Left for later",
            Self::Diff => "Diff",
            Self::Cost => "Cost",
            Self::Checks => "Checks",
            Self::Steps => "Steps",
            Self::Turns => "Turn log",
        }
    }

    /// Whether `summary` shows it open before anyone folds it: decisions, what was left, and checks that failed or never
    /// ran ask to be read.
    #[must_use]
    pub fn opens_first(self, summary: &FinishedSummary) -> bool {
        match self {
            Self::Decisions | Self::Left => true,
            Self::Diff | Self::Cost | Self::Steps | Self::Turns => false,
            Self::Checks => {
                let local = local_checks(summary).count();
                let ran = local > 0 || summary.facts.checks_passed.is_some();

                !ran || failed_local(summary) > 0 || summary.facts.checks_failed > Some(0)
            }
        }
    }

    /// The line a closed section still shows.
    #[must_use]
    pub fn digest(self, summary: &FinishedSummary, turns: &TurnLog) -> String {
        match self {
            Self::Decisions => summary.facts.decisions.len().to_string(),
            Self::Left => summary.facts.left.len().to_string(),
            Self::Diff => shipped_size(&summary.facts),
            Self::Cost => cost_digest(summary),
            Self::Checks => checks_digest(summary),
            Self::Steps => steps_digest(summary),
            Self::Turns => turns.digest(summary.facts.agent_ms),
        }
    }
}

/// The local checks of every layer.
pub fn local_checks(summary: &FinishedSummary) -> impl Iterator<Item = &FinishedCheck> {
    summary.steps.iter().flat_map(|step| &step.checks)
}

fn failed_local(summary: &FinishedSummary) -> usize {
    local_checks(summary).filter(|check| !check.passed).count()
}

/// The pull requests' CI checks in words.
#[must_use]
pub fn ci_line(facts: &FinishedFacts) -> String {
    facts.checks_passed.zip(facts.checks_failed).map_or_else(
        || format!("CI: {UNRECORDED}"),
        |(passed, failed)| format!("CI: {passed} passed, {failed} failed"),
    )
}

fn checks_digest(summary: &FinishedSummary) -> String {
    let total = local_checks(summary).count();
    let local = match (total, failed_local(summary)) {
        (0, _) => format!("local checks {UNRECORDED}"),
        (total, 0) => format!("{total} local passed"),
        (total, failed) => format!("{failed} of {total} local failed"),
    };

    format!("{local} · {}", ci_line(&summary.facts))
}

/// The cost section: each figure by its name.
#[must_use]
pub fn cost_rows(facts: &FinishedFacts) -> [(&'static str, String); 4] {
    let said = |value: Option<String>| value.unwrap_or_else(|| UNRECORDED.to_owned());

    [
        ("Agent time", said(facts.agent_ms.map(brief_millis))),
        ("Waiting on you", said(facts.waiting_ms.map(brief_millis))),
        (
            "Tool calls",
            said(facts.tool_calls.map(|count| count.to_string())),
        ),
        (
            "Context used",
            said(facts.context_pct.map(|pct| format!("{pct}%"))),
        ),
    ]
}

fn cost_digest(summary: &FinishedSummary) -> String {
    let facts = &summary.facts;
    let usd = summary.cost.and_then(|cost| cost.usd);
    let parts: Vec<String> = [
        usd.map(|_| format!("{} total", money(usd.as_ref(), false))),
        facts
            .agent_ms
            .map(|ms| format!("{} agent", brief_millis(ms))),
        facts
            .waiting_ms
            .map(|ms| format!("{} waiting on you", brief_millis(ms))),
        facts.tool_calls.map(|count| format!("{count} tool calls")),
    ]
    .into_iter()
    .flatten()
    .collect();

    if parts.is_empty() {
        UNRECORDED.to_owned()
    } else {
        parts.join(", ")
    }
}

fn steps_digest(summary: &FinishedSummary) -> String {
    let count = |wanted: StepStatus| {
        summary
            .steps
            .iter()
            .filter(|step| step.state == Some(wanted))
            .count()
    };
    let recorded = summary.steps.iter().any(|step| step.state.is_some());

    if recorded {
        format!(
            "{} done, {} failed, {} skipped",
            count(StepStatus::Done),
            count(StepStatus::Failed),
            count(StepStatus::Skipped)
        )
    } else {
        UNRECORDED.to_owned()
    }
}

/// How the work ended, in the card's first word.
#[must_use]
pub fn outcome_word(summary: &FinishedSummary) -> String {
    match summary.facts.pr_state.as_deref() {
        Some("merged") => "Merged".to_owned(),
        Some("closed") => "Closed, not merged".to_owned(),
        _ => summary.ended.clone(),
    }
}

/// Who merged or closed it; nothing when nobody did either.
#[must_use]
pub fn outcome_by(facts: &FinishedFacts) -> Option<String> {
    facts.pr_state.as_ref().map(|_| {
        facts
            .by
            .as_ref()
            .map_or_else(|| format!("by whom {UNRECORDED}"), |by| format!("by {by}"))
    })
}

#[must_use]
pub fn shipped_text(facts: &FinishedFacts) -> String {
    facts
        .shipped
        .clone()
        .unwrap_or_else(|| UNRECORDED.to_owned())
}

/// The size of what shipped.
#[must_use]
pub fn shipped_size(facts: &FinishedFacts) -> String {
    match (facts.pr_state.as_deref(), facts.added.zip(facts.removed)) {
        (Some("closed"), _) => "Nothing was merged".to_owned(),
        (_, Some((added, removed))) => format!("+{added} \u{2212}{removed}"),
        (_, None) => format!("lines {UNRECORDED}"),
    }
}

/// A thing left for later in one line: its ticket, then its title or finding.
#[must_use]
pub fn left_line(left: &FinishedLeft) -> String {
    [left.id.as_deref(), left.text.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

/// What was left for later, a line each.
#[must_use]
pub fn left_lines(facts: &FinishedFacts) -> Vec<String> {
    if facts.left.is_empty() {
        return vec![UNRECORDED.to_owned()];
    }

    facts.left.iter().map(left_line).collect()
}

/// Who decided and how long before `now` (epoch ms), whichever is recorded; `not recorded` when neither is.
#[must_use]
pub fn decided_by(decision: &FinishedDecision, now: u64) -> String {
    let who = decision.who.clone();
    let age = decision.at.map(|at| row_age(at, now));

    match (who, age) {
        (Some(who), Some(age)) => format!("{who} \u{b7} {age}"),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => UNRECORDED.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn summary(facts: &serde_json::Value, checks: &[bool]) -> FinishedSummary {
        let checks: Vec<_> = checks
            .iter()
            .map(|passed| serde_json::json!({ "command": "t", "passed": passed, "detail": "" }))
            .collect();

        serde_json::from_value(serde_json::json!({
            "ws": "w", "ended": "removed (rm)", "at": 1, "facts": facts,
            "steps": [{ "key": "checks", "label": "checks", "body": "", "images": [], "links": [], "checks": checks }]
        }))
        .expect("a summary")
    }

    #[rstest]
    #[case::passed(serde_json::json!({}), &[true], false)]
    #[case::local_failed(serde_json::json!({}), &[true, false], true)]
    #[case::never_ran(serde_json::json!({}), &[], true)]
    #[case::ci_only(serde_json::json!({ "checksPassed": 2, "checksFailed": 0 }), &[], false)]
    #[case::ci_failed(serde_json::json!({ "checksPassed": 2, "checksFailed": 1 }), &[true], true)]
    fn checks_open_on_a_failed_or_unrun_check(
        #[case] facts: serde_json::Value,
        #[case] checks: &[bool],
        #[case] open: bool,
    ) {
        assert_eq!(
            FinishedSection::Checks.opens_first(&summary(&facts, checks)),
            open
        );
    }

    #[test]
    fn what_was_not_recorded_says_so_and_never_zero() {
        let found = summary(&serde_json::json!({}), &[]);

        assert_eq!(
            FinishedSection::ALL.map(|section| section.digest(&found, &TurnLog::default())),
            [
                "0",
                "0",
                "lines not recorded",
                "not recorded",
                "local checks not recorded · CI: not recorded",
                "not recorded",
                "reading\u{2026}",
            ]
        );
        assert_eq!(
            cost_rows(&found.facts).map(|(_, value)| value),
            ["not recorded"; 4]
        );
        assert_eq!(
            (
                shipped_text(&found.facts),
                shipped_size(&found.facts),
                left_lines(&found.facts),
                outcome_word(&found),
                outcome_by(&found.facts),
            ),
            (
                "not recorded".to_owned(),
                "lines not recorded".to_owned(),
                vec!["not recorded".to_owned()],
                "removed (rm)".to_owned(),
                None,
            )
        );
    }

    #[test]
    fn a_closed_unmerged_workspace_says_so() {
        let found = summary(
            &serde_json::json!({ "prState": "closed", "added": 3, "removed": 1, "left": [{ "id": "9" }] }),
            &[],
        );

        assert_eq!(
            (
                outcome_word(&found),
                outcome_by(&found.facts),
                shipped_size(&found.facts),
                left_lines(&found.facts),
            ),
            (
                "Closed, not merged".to_owned(),
                Some("by whom not recorded".to_owned()),
                "Nothing was merged".to_owned(),
                vec!["9".to_owned()],
            )
        );
    }
    #[test]
    fn only_a_section_with_something_to_show_is_drawn() {
        let none = summary(&serde_json::json!({}), &[]);
        let some = summary(
            &serde_json::json!({
                "decisions": [{ "what": "Ship? Yes" }],
                "left": [{ "id": "9", "text": "Purge old rows" }, { "text": "No test (a.rs:4)" }]
            }),
            &[],
        );
        let drawn = |found: &FinishedSummary| {
            FinishedSection::ALL
                .into_iter()
                .filter(|section| section.shown(found))
                .map(FinishedSection::title)
                .collect::<Vec<_>>()
        };

        assert_eq!(
            (drawn(&none), drawn(&some), left_lines(&some.facts)),
            (
                vec!["Diff", "Cost", "Checks", "Steps", "Turn log"],
                vec![
                    "Decisions",
                    "Left for later",
                    "Diff",
                    "Cost",
                    "Checks",
                    "Steps",
                    "Turn log"
                ],
                vec!["9 Purge old rows".to_owned(), "No test (a.rs:4)".to_owned()]
            )
        );
    }

    #[rstest]
    #[case::both(r#"{"what":"x","who":"you","at":1000}"#, "you \u{b7} 2h ago")]
    #[case::who_only(r#"{"what":"x","who":"agent"}"#, "agent")]
    #[case::neither(r#"{"what":"x"}"#, "not recorded")]
    fn a_decision_says_who_and_when_it_knows(#[case] decision: &str, #[case] want: &str) {
        let decision: FinishedDecision = serde_json::from_str(decision).expect("a decision");

        assert_eq!(decided_by(&decision, 7_201_000), want);
    }

    #[test]
    fn a_closed_cost_section_leads_with_the_total() {
        let mut costed = summary(&serde_json::json!({}), &[]);
        costed.cost = serde_json::from_str(r#"{"usd":3.5}"#).expect("totals");

        assert_eq!(
            FinishedSection::Cost.digest(&costed, &TurnLog::default()),
            "$3.50 total"
        );
    }
}
