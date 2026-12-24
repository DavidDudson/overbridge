//! The PR triage pane: each PR's stage (what to do about it) and the list grouped by stage, what needs the user first.
//!
//! The stages and their order are those of the terminal pane's `stageOf` in `src/pr-stage.ts`, so both panes agree,
//! except its `gated` test: the model has no such field, so a gated PR with green checks shows as ready here.

use ob_proto::gui::{PrRow, Prs};

use crate::requests::Command;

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
    } else if decision == Some("CHANGES_REQUESTED")
        || (pr.group.is_none() && pr.human_threads.unwrap_or_default() > 0)
    {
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

/// One PR of a stack, with how many layers it sits above the bottom one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer<'model> {
    /// The PR.
    pub row: &'model PrRow,
    /// 0 for the bottom PR, one more for each layer it sits on.
    pub depth: usize,
}

/// Every stack of two or more PRs in `list`, each bottom first with branches following their parent.
///
/// A PR sits on another when its base is the other's head branch in the same repo. Merged PRs, PRs with no head branch and head
/// branches that two PRs share link nothing. The row has no fork flag, so a fork's PR that shares a branch name with
/// a listed one can link wrongly; the server's list is of one user's own repos.
#[must_use]
pub fn stacks(list: &Prs) -> Vec<Vec<Layer<'_>>> {
    let open: Vec<&PrRow> = list
        .rows
        .iter()
        .filter(|pr| pr.merged != Some(true) && pr.branch.is_some())
        .collect();
    let heads_of = |repo: &str, branch: &str| -> Vec<&PrRow> {
        open.iter()
            .copied()
            .filter(|pr| pr.repo == repo && pr.branch.as_deref() == Some(branch))
            .collect()
    };
    let parent_of = |pr: &PrRow| -> Option<&PrRow> {
        let base = pr
            .base
            .as_deref()
            .filter(|base| pr.branch.as_deref() != Some(*base))?;
        match heads_of(&pr.repo, base).as_slice() {
            [only] => Some(*only),
            _other => None,
        }
    };
    let children_of = |parent: &PrRow| -> Vec<&PrRow> {
        let mut found: Vec<&PrRow> = open
            .iter()
            .copied()
            .filter(|pr| parent_of(pr).is_some_and(|up| std::ptr::eq(up, parent)))
            .collect();
        found.sort_by_key(|pr| pr.number);
        found
    };

    let mut out = Vec::new();
    for bottom in open.iter().copied().filter(|pr| parent_of(pr).is_none()) {
        let mut layers = Vec::new();
        let mut todo = vec![(bottom, 0_usize)];
        while let Some((row, depth)) = todo.pop() {
            if layers
                .iter()
                .any(|seen: &Layer<'_>| std::ptr::eq(seen.row, row))
            {
                continue;
            }
            layers.push(Layer { row, depth });
            todo.extend(
                children_of(row)
                    .into_iter()
                    .rev()
                    .map(|child| (child, depth.saturating_add(1))),
            );
        }
        if layers.len() > 1 {
            out.push(layers);
        }
    }
    out
}

/// The `overbridge` arguments that start a workspace on the PR of a row.
#[must_use]
pub fn start_workspace(pr: &PrRow) -> Command {
    Command(vec![
        "checkout".to_owned(),
        pr.repo.clone(),
        format!("#{}", pr.number),
    ])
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
            head: None,
            group: None,
            via: None,
            bots: None,
            silenced: None,
            review: None,
        }
    }

    #[rstest]
    #[case::merged_beats_all(PrRow { merged: Some(true), queued: Some(true), ci: Some("failure".to_owned()), ..pr(1) }, Stage::Merged)]
    #[case::queued_beats_red(PrRow { queued: Some(true), ci: Some("failure".to_owned()), ..pr(1) }, Stage::Queued)]
    #[case::conflicting(PrRow { mergeable: Some("CONFLICTING".to_owned()), ..pr(1) }, Stage::Conflict)]
    #[case::dirty(PrRow { merge_state: Some("DIRTY".to_owned()), ..pr(1) }, Stage::Conflict)]
    #[case::failing_beats_threads(PrRow { ci: Some("failure".to_owned()), human_threads: Some(2), ..pr(1) }, Stage::Failing)]
    #[case::open_thread(PrRow { human_threads: Some(1), ..pr(1) }, Stage::Changes)]
    #[case::a_review_rows_thread_does_not_count(PrRow { human_threads: Some(1), group: Some("direct".to_owned()), ..pr(1) }, Stage::Ready)]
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

    fn on(number: u64, branch: &str, base: &str) -> PrRow {
        PrRow {
            branch: Some(branch.to_owned()),
            base: Some(base.to_owned()),
            ..pr(number)
        }
    }

    fn numbers(stack: &[Layer<'_>]) -> Vec<(u64, usize)> {
        stack
            .iter()
            .map(|layer| (layer.row.number, layer.depth))
            .collect()
    }

    #[test]
    fn stacks_link_base_to_head_bottom_first_and_skip_lone_merged_and_cross_repo_prs() {
        let other = PrRow {
            repo: "lib".to_owned(),
            ..on(9, "c", "b")
        };
        let list = Prs {
            kind: "prs".to_owned(),
            at: 0,
            rows: vec![
                on(3, "c", "b"),
                on(1, "a", "main"),
                on(2, "b", "a"),
                on(4, "d", "b"),
                on(5, "solo", "main"),
                PrRow {
                    merged: Some(true),
                    ..on(6, "m", "main")
                },
                on(7, "n", "m"),
                other,
            ],
        };

        let got: Vec<Vec<(u64, usize)>> =
            stacks(&list).iter().map(|stack| numbers(stack)).collect();

        assert_eq!(got, [vec![(1, 0), (2, 1), (3, 2), (4, 2)]]);
    }

    #[test]
    fn a_shared_head_branch_links_nothing() {
        let list = Prs {
            kind: "prs".to_owned(),
            at: 0,
            rows: vec![on(1, "a", "main"), on(2, "a", "main"), on(3, "b", "a")],
        };

        assert_eq!(stacks(&list), Vec::<Vec<Layer<'_>>>::new());
    }

    #[test]
    fn starting_a_workspace_picks_the_pr_up_by_number() {
        assert_eq!(
            start_workspace(&pr(42)),
            Command(vec![
                "checkout".to_owned(),
                "app".to_owned(),
                "#42".to_owned()
            ])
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
