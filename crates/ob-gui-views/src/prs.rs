//! The PR triage pane: each PR's stage (what to do about it) and the list grouped by stage, what needs the user first.
//!
//! The stages and their order are those of the terminal pane's `stageOf` in `src/pr-stage.ts`, so both panes agree,
//! except its `gated` test: the model has no such field, so a gated PR with green checks shows as ready here.

use ob_proto::gui::{PrRow, Prs};

/// Where a PR stands, in the order the list shows them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Stage {
    /// Conflicts with its base.
    Conflict,
    /// A check failed.
    Failing,
    /// Changes requested or a human thread is open.
    Changes,
    /// Behind its base.
    Behind,
    /// A draft.
    Draft,
    /// Checks are running.
    Running,
    /// Waiting on a review.
    Review,
    /// Nothing stands in the way.
    Ready,
    /// In the merge queue.
    Queued,
    /// Merged.
    Merged,
}

impl Stage {
    /// The heading of the section.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Conflict => "Conflicting",
            Self::Failing => "Checks failing",
            Self::Changes => "Changes requested",
            Self::Behind => "Behind base",
            Self::Draft => "Draft",
            Self::Running => "Checks running",
            Self::Review => "Needs review",
            Self::Ready => "Ready to merge",
            Self::Queued => "Merge queue",
            Self::Merged => "Merged",
        }
    }
}

/// The PRs at one stage, in the order the server sent them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'model> {
    /// The stage.
    pub stage: Stage,
    /// Its PRs.
    pub rows: Vec<&'model PrRow>,
}

/// The first stage that applies. Merged and queued win over everything; auto-merge does not, since it cannot finish
/// while the PR is red, conflicting or blocked.
#[must_use]
pub fn stage_of(pr: &PrRow) -> Stage {
    let conflicted = pr.mergeable.as_deref() == Some("CONFLICTING")
        || pr.merge_state.as_deref() == Some("DIRTY");
    let decision = pr.decision.as_deref();

    if pr.merged == Some(true) {
        Stage::Merged
    } else if pr.queued == Some(true) {
        Stage::Queued
    } else if conflicted {
        Stage::Conflict
    } else if pr.ci.as_deref() == Some("failure") {
        Stage::Failing
    } else if decision == Some("CHANGES_REQUESTED") || pr.human_threads.unwrap_or_default() > 0 {
        Stage::Changes
    } else if pr.merge_state.as_deref() == Some("BEHIND") {
        Stage::Behind
    } else if pr.draft {
        Stage::Draft
    } else if pr.ci.as_deref() == Some("pending") {
        Stage::Running
    } else if decision == Some("REVIEW_REQUIRED") || pr.merge_state.as_deref() == Some("BLOCKED") {
        Stage::Review
    } else {
        Stage::Ready
    }
}

/// The list grouped by stage, stages with no PR left out.
#[must_use]
pub fn sections(list: &Prs) -> Vec<Section<'_>> {
    let mut staged: Vec<(Stage, &PrRow)> = list.rows.iter().map(|pr| (stage_of(pr), pr)).collect();
    staged.sort_by_key(|(stage, _pr)| *stage);

    let mut out: Vec<Section<'_>> = Vec::new();
    for (stage, pr) in staged {
        match out.last_mut() {
            Some(section) if section.stage == stage => section.rows.push(pr),
            _other => out.push(Section {
                stage,
                rows: vec![pr],
            }),
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn pr(number: u64) -> PrRow {
        PrRow {
            repo: "app".to_owned(),
            number,
            title: format!("pr {number}"),
            url: format!("https://example.test/{number}"),
            author: "me".to_owned(),
            draft: false,
            updated_at: String::new(),
            mergeable: None,
            merge_state: None,
            human_threads: None,
            bot_threads: None,
            branch: None,
            base: None,
            review_requested: None,
            queued: None,
            auto_merge: None,
            merged: None,
            ci: None,
            failing: None,
            decision: None,
        }
    }

    #[rstest]
    #[case::merged_beats_all(PrRow { merged: Some(true), queued: Some(true), ci: Some("failure".to_owned()), ..pr(1) }, Stage::Merged)]
    #[case::queued_beats_red(PrRow { queued: Some(true), ci: Some("failure".to_owned()), ..pr(1) }, Stage::Queued)]
    #[case::conflicting(PrRow { mergeable: Some("CONFLICTING".to_owned()), ..pr(1) }, Stage::Conflict)]
    #[case::dirty(PrRow { merge_state: Some("DIRTY".to_owned()), ..pr(1) }, Stage::Conflict)]
    #[case::failing_beats_threads(PrRow { ci: Some("failure".to_owned()), human_threads: Some(2), ..pr(1) }, Stage::Failing)]
    #[case::open_thread(PrRow { human_threads: Some(1), ..pr(1) }, Stage::Changes)]
    #[case::changes_requested(PrRow { decision: Some("CHANGES_REQUESTED".to_owned()), ..pr(1) }, Stage::Changes)]
    #[case::behind_beats_draft(PrRow { merge_state: Some("BEHIND".to_owned()), draft: true, ..pr(1) }, Stage::Behind)]
    #[case::draft(PrRow { draft: true, ..pr(1) }, Stage::Draft)]
    #[case::running(PrRow { ci: Some("pending".to_owned()), ..pr(1) }, Stage::Running)]
    #[case::review_required(PrRow { decision: Some("REVIEW_REQUIRED".to_owned()), ..pr(1) }, Stage::Review)]
    #[case::blocked(PrRow { merge_state: Some("BLOCKED".to_owned()), ..pr(1) }, Stage::Review)]
    #[case::auto_merge_is_not_a_stage(PrRow { auto_merge: Some(true), ..pr(1) }, Stage::Ready)]
    #[case::clean(pr(1), Stage::Ready)]
    fn a_pr_is_at_the_first_stage_that_applies(#[case] row: PrRow, #[case] want: Stage) {
        assert_eq!(stage_of(&row), want);
    }

    #[test]
    fn sections_follow_stage_order_keep_server_order_inside_and_omit_empty_ones() {
        let list = Prs {
            kind: "prs".to_owned(),
            at: 0,
            rows: vec![
                pr(1),
                PrRow {
                    draft: true,
                    ..pr(2)
                },
                pr(3),
                PrRow {
                    ci: Some("failure".to_owned()),
                    ..pr(4)
                },
            ],
        };

        let got: Vec<(Stage, Vec<u64>)> = sections(&list)
            .into_iter()
            .map(|section| {
                (
                    section.stage,
                    section.rows.iter().map(|row| row.number).collect(),
                )
            })
            .collect();

        assert_eq!(
            got,
            [
                (Stage::Failing, vec![4]),
                (Stage::Draft, vec![2]),
                (Stage::Ready, vec![1, 3]),
            ]
        );
    }

    #[test]
    fn the_recorded_prs_fixture_sorts_into_sections() {
        let text = include_str!("../../../proto/fixtures/gui/gui-prs.full.json");
        let list: Prs = serde_json::from_str(text).expect("fixture parses");

        assert_eq!(
            sections(&list)
                .iter()
                .map(|section| section.rows.len())
                .sum::<usize>(),
            list.rows.len()
        );
    }
}
