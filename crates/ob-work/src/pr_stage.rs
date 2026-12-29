//! Where one of my PRs stands and the one thing to do about it, over a row of the `prs` list.

use serde_json::Value;

/// Stages in the order the list shows them: what needs me first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    Conflict,
    Failing,
    Changes,
    Behind,
    Draft,
    Running,
    Review,
    Ready,
    Queued,
    Merged,
}

impl Stage {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Conflict => "conflict",
            Self::Failing => "failing",
            Self::Changes => "changes",
            Self::Behind => "behind",
            Self::Draft => "draft",
            Self::Running => "running",
            Self::Review => "review",
            Self::Ready => "ready",
            Self::Queued => "queued",
            Self::Merged => "merged",
        }
    }
}

/// The fields of a row the stage reads (`StageInput`).
pub(crate) struct Facts<'row> {
    row: &'row Value,
}

impl<'row> Facts<'row> {
    pub(crate) const fn of(row: &'row Value) -> Self {
        Self { row }
    }

    fn flag(&self, key: &str) -> bool {
        self.row.get(key).and_then(Value::as_bool) == Some(true)
    }

    fn word(&self, key: &str) -> Option<&'row str> {
        self.row.get(key).and_then(Value::as_str)
    }

    fn human_threads(&self) -> i64 {
        self.row
            .get("humanThreads")
            .and_then(Value::as_i64)
            .unwrap_or(0)
    }

    fn is_conflicted(&self) -> bool {
        self.word("mergeable") == Some("CONFLICTING") || self.word("mergeState") == Some("DIRTY")
    }
}

/// First stage that applies. Merged and queued override all; auto-merge does not, as it cannot finish while the PR
/// is red, conflicting or blocked.
pub(crate) fn stage_of(facts: &Facts<'_>) -> Stage {
    let decision = facts.word("decision");
    let ci = facts.word("ci");
    let asked = decision == Some("CHANGES_REQUESTED") || facts.human_threads() > 0;

    if facts.flag("merged") {
        Stage::Merged
    } else if facts.flag("queued") {
        Stage::Queued
    } else if facts.is_conflicted() {
        Stage::Conflict
    } else if ci == Some("failure") {
        Stage::Failing
    } else if asked && !facts.flag("busy") {
        Stage::Changes
    } else if facts.word("mergeState") == Some("BEHIND") {
        Stage::Behind
    } else if facts.flag("draft") {
        Stage::Draft
    } else if ci == Some("pending") {
        Stage::Running
    } else if asked
        || decision == Some("REVIEW_REQUIRED")
        || facts.word("mergeState") == Some("BLOCKED")
        || facts.flag("gated")
    {
        Stage::Review
    } else {
        Stage::Ready
    }
}

fn changes_text(facts: &Facts<'_>) -> String {
    if facts.word("decision") == Some("CHANGES_REQUESTED") {
        "address review".to_owned()
    } else {
        let plural = if facts.human_threads() == 1 { "" } else { "s" };

        format!("reply to {} thread{plural}", facts.human_threads())
    }
}

/// The recommended next step: its words for the Next column, and whether taking it is mine rather than waiting on CI or a reviewer.
fn next_step(facts: &Facts<'_>) -> (String, bool) {
    let step = |text: &str, mine: bool| {
        let auto = facts.flag("autoMerge") && !facts.flag("queued") && !facts.flag("merged");

        (
            if auto {
                format!("{text}+auto")
            } else {
                text.to_owned()
            },
            mine,
        )
    };

    match stage_of(facts) {
        Stage::Merged => step("done", false),
        Stage::Queued => step("in merge queue", false),
        Stage::Conflict => step("fix conflicts", true),
        Stage::Failing => step("rerun or fix CI", true),
        Stage::Changes => step(&changes_text(facts), true),
        Stage::Behind => step("update branch", true),
        Stage::Draft if facts.word("ci") == Some("pending") => step("wait: CI", false),
        Stage::Draft => step("mark ready", true),
        Stage::Running => step("wait: CI", false),
        Stage::Review
            if facts.flag("busy")
                && (facts.word("decision") == Some("CHANGES_REQUESTED")
                    || facts.human_threads() > 0) =>
        {
            step("wait: agent", false)
        }
        Stage::Review if facts.word("decision") != Some("REVIEW_REQUIRED") => {
            step("blocked by rules", true)
        }
        Stage::Review if facts.flag("reviewRequested") => step("wait: reviewer", false),
        Stage::Review => step("request review", true),
        Stage::Ready => step("merge", true),
    }
}

pub(crate) fn next_of(facts: &Facts<'_>) -> String {
    next_step(facts).0
}

/// Whether the next step is mine to take.
pub(crate) fn needs_me(facts: &Facts<'_>) -> bool {
    next_step(facts).1
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::{Value, json};

    use super::{Facts, needs_me, next_of, stage_of};

    #[rstest]
    #[case::merged_beats_all(json!({"merged": true, "queued": true, "mergeable": "CONFLICTING"}), "merged", "done", false)]
    #[case::queued(json!({"queued": true, "ci": "failure"}), "queued", "in merge queue", false)]
    #[case::conflict_by_mergeable(json!({"mergeable": "CONFLICTING"}), "conflict", "fix conflicts", true)]
    #[case::conflict_by_state(json!({"mergeState": "DIRTY", "ci": "failure"}), "conflict", "fix conflicts", true)]
    #[case::failing(json!({"ci": "failure", "draft": true}), "failing", "rerun or fix CI", true)]
    #[case::changes_requested(json!({"decision": "CHANGES_REQUESTED"}), "changes", "address review", true)]
    #[case::one_thread(json!({"humanThreads": 1}), "changes", "reply to 1 thread", true)]
    #[case::two_threads(json!({"humanThreads": 2}), "changes", "reply to 2 threads", true)]
    #[case::busy_holds_the_changes(json!({"decision": "CHANGES_REQUESTED", "busy": true}), "review", "wait: agent", false)]
    #[case::behind(json!({"mergeState": "BEHIND", "draft": true}), "behind", "update branch", true)]
    #[case::draft_waiting(json!({"draft": true, "ci": "pending"}), "draft", "wait: CI", false)]
    #[case::draft_ready_to_mark(json!({"draft": true, "ci": "success"}), "draft", "mark ready", true)]
    #[case::running(json!({"ci": "pending"}), "running", "wait: CI", false)]
    #[case::review_asked(json!({"decision": "REVIEW_REQUIRED", "reviewRequested": true}), "review", "wait: reviewer", false)]
    #[case::review_unasked(json!({"decision": "REVIEW_REQUIRED"}), "review", "request review", true)]
    #[case::blocked_by_rules(json!({"mergeState": "BLOCKED"}), "review", "blocked by rules", true)]
    #[case::gated(json!({"gated": true, "decision": "REVIEW_REQUIRED"}), "review", "request review", true)]
    #[case::ready(json!({"ci": "success", "mergeState": "CLEAN"}), "ready", "merge", true)]
    #[case::auto_merge_adds_a_suffix(json!({"autoMerge": true}), "ready", "merge+auto", true)]
    #[case::auto_merge_is_moot_once_queued(json!({"autoMerge": true, "queued": true}), "queued", "in merge queue", false)]
    fn a_row_reads_as_its_stage_and_next_step(
        #[case] row: Value,
        #[case] stage: &str,
        #[case] next: &str,
        #[case] mine: bool,
    ) {
        let facts = Facts::of(&row);

        assert_eq!(stage_of(&facts).name(), stage);
        assert_eq!(next_of(&facts), next);
        assert_eq!(needs_me(&facts), mine);
    }
}
