//! PRs grouped by stage (what to do about each), what needs the user first.

pub use ob_prlist::Stage;
use std::collections::BTreeSet;

use ob_action::Action;
use ob_prlist::{PrAction, StageFacts};
use ob_proto::gui::{PrRow, Prs};
use serde_json::Value;

use crate::call::ActionCall;
use crate::requests::Command;

/// PRs in server order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section<'model> {
    pub stage: Stage,
    pub rows: Vec<&'model PrRow>,
}

/// The row's [`Stage`]. A row of the reviews list is someone else's PR, so its open threads are not the user's to answer.
#[must_use]
pub fn stage_of(pr: &PrRow) -> Stage {
    ob_prlist::stage_of(facts(pr))
}

/// What the PR's state lets the user do to it.
#[must_use]
pub fn actions_of(pr: &PrRow) -> Vec<PrAction> {
    ob_prlist::actions_of(facts(pr), pr.auto_merge == Some(true))
}

fn facts(pr: &PrRow) -> StageFacts<'_> {
    StageFacts {
        merged: pr.merged == Some(true),
        queued: pr.queued == Some(true),
        draft: pr.draft,
        gated: pr.gated == Some(true),
        human_threads: match pr.group {
            None => pr.human_threads.unwrap_or_default(),
            Some(_) => 0,
        },
        mergeable: pr.mergeable.as_deref(),
        merge_state: pr.merge_state.as_deref(),
        ci: pr.ci.as_deref(),
        decision: pr.decision.as_deref(),
        busy: pr.busy == Some(true),
    }
}

/// A PR of a stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer<'model> {
    pub row: &'model PrRow,
    /// 0 for the bottom PR, one more per layer.
    pub depth: usize,
}

/// Stacks of two or more PRs, each bottom first with branches following their parent.
///
/// A PR sits on another when its base is the other's head branch in the same repo. Merged PRs, PRs with no head branch and head
/// branches that two PRs share link nothing. The row has no fork flag, so a fork's PR sharing a branch name with a listed one
/// can link wrongly; the server's list is of one user's own repos.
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

/// One row of your list: a PR on its own, a layer of an open stack, or a folded stack shown as its bottom PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry<'model> {
    pub row: &'model PrRow,
    /// Every PR of the row's stack, bottom first. Empty outside a stack.
    pub stack: Vec<&'model PrRow>,
    pub depth: usize,
    pub folded: bool,
}

impl<'model> Entry<'model> {
    /// The PRs a key on this row is about: the whole stack while it is folded.
    #[must_use]
    pub fn own(&self) -> Vec<&'model PrRow> {
        if self.folded {
            self.stack.clone()
        } else {
            vec![self.row]
        }
    }
}

/// [`sections`] with each stack kept together, folded unless `expanded` holds one of its URLs. A stack takes the most
/// urgent stage of its layers, so folding never hides what needs the user.
#[must_use]
pub fn listing<'model>(
    list: &'model Prs,
    expanded: &BTreeSet<String>,
) -> Vec<(Stage, Vec<Entry<'model>>)> {
    let stacks = stacks(list);
    let holding = |pr: &PrRow| {
        stacks
            .iter()
            .find(|stack| stack.iter().any(|layer| std::ptr::eq(layer.row, pr)))
    };
    let mut grouped: Vec<(Stage, Vec<Entry<'model>>)> = list
        .rows
        .iter()
        .filter_map(|pr| {
            let Some(stack) = holding(pr) else {
                let alone = Entry {
                    row: pr,
                    stack: Vec::new(),
                    depth: 0,
                    folded: false,
                };
                return Some((stage_of(pr), vec![alone]));
            };
            stack.first().filter(|layer| std::ptr::eq(layer.row, pr))?;
            let rows: Vec<&PrRow> = stack.iter().map(|layer| layer.row).collect();
            let stage = rows.iter().map(|row| stage_of(row)).min()?;
            let folded = !stack.iter().any(|layer| expanded.contains(&layer.row.url));
            let shown = stack.iter().take(if folded { 1 } else { stack.len() });
            let entries = shown
                .map(|layer| Entry {
                    row: layer.row,
                    stack: rows.clone(),
                    depth: layer.depth,
                    folded,
                })
                .collect();
            Some((stage, entries))
        })
        .collect();
    grouped.sort_by_key(|(stage, _entries)| *stage);

    let mut out: Vec<(Stage, Vec<Entry<'model>>)> = Vec::new();
    for (stage, entries) in grouped {
        match out.last_mut() {
            Some((tail, rows)) if *tail == stage => rows.extend(entries),
            _other => out.push((stage, entries)),
        }
    }

    out
}

/// A forced read that failed over a cached list answers 200 with the error beside the old rows.
///
/// # Errors
///
/// The server's reason the list could not be read again.
pub fn refresh_outcome(body: &str) -> Result<(), String> {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|reply| {
            reply
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .map_or(Ok(()), Err)
}

/// `overbridge` arguments that start a workspace on the PR.
#[must_use]
pub fn start_workspace(pr: &PrRow) -> Command {
    Command(vec![
        "checkout".to_owned(),
        pr.repo.clone(),
        format!("#{}", pr.number),
    ])
}

/// What a list row can be asked to do to its PR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAct {
    Pr(PrAction),
    Watch,
    Wake,
}

impl RowAct {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Pr(PrAction::Merge) => "Merge",
            Self::Pr(PrAction::Ready) => "Mark ready",
            Self::Pr(PrAction::Update) => "Update branch",
            Self::Pr(PrAction::Rerun) => "Rerun failed checks",
            Self::Pr(PrAction::Auto) => "Turn on auto-merge",
            Self::Pr(PrAction::NoAuto) => "Stop auto-merge",
            Self::Watch => "Watch or pause",
            Self::Wake => "Wake the workspace",
        }
    }

    /// The action `key` names, offered or not.
    #[must_use]
    pub fn named(key: &str) -> Option<Self> {
        match key {
            "m" => Some(Self::Pr(PrAction::Merge)),
            "y" => Some(Self::Pr(PrAction::Ready)),
            "u" => Some(Self::Pr(PrAction::Update)),
            "R" => Some(Self::Pr(PrAction::Rerun)),
            "A" => Some(Self::Pr(PrAction::Auto)),
            "w" => Some(Self::Watch),
            "W" => Some(Self::Wake),
            _ => None,
        }
    }

    /// The server is told the head the user was shown, so a push since then refuses the action.
    #[must_use]
    pub fn call(self, pr: &PrRow) -> ActionCall {
        let (action, with_head) = match self {
            Self::Pr(PrAction::Merge) => (Action::PrMerge, true),
            Self::Pr(PrAction::Ready) => (Action::PrReady, true),
            Self::Pr(PrAction::Update) => (Action::PrUpdate, true),
            Self::Pr(PrAction::Rerun) => (Action::PrRerun, true),
            Self::Pr(PrAction::Auto) => (Action::PrAuto, true),
            Self::Pr(PrAction::NoAuto) => (Action::PrNoAuto, true),
            Self::Watch => (Action::WatchToggle, false),
            Self::Wake => (Action::WatchWake, false),
        };
        let reference = format!("{}#{}", pr.repo, pr.number);
        let args = std::iter::once(("ref", reference))
            .chain(
                pr.head
                    .clone()
                    .filter(|_| with_head)
                    .map(|head| ("head", head)),
            )
            .map(|(key, value)| (key.to_owned(), value.into()))
            .collect();

        ActionCall { action, args }
    }
}

/// A merged PR offers nothing. Whether it is watched is the server's to say.
#[must_use]
pub fn offers(pr: &PrRow) -> Vec<RowAct> {
    if pr.merged == Some(true) {
        return Vec::new();
    }

    actions_of(pr)
        .into_iter()
        .map(RowAct::Pr)
        .chain([RowAct::Watch, RowAct::Wake])
        .collect()
}

/// Stages with no PR are left out.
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

    #[rstest]
    #[case::fresh(r#"{"served":"fresh"}"#, None)]
    #[case::stale_after_a_failed_read(
        r#"{"served":"stale","error":"rate limited"}"#,
        Some("rate limited")
    )]
    #[case::not_json("ok", None)]
    fn a_refresh_reply_names_its_failure(#[case] body: &str, #[case] why: Option<&str>) {
        assert_eq!(refresh_outcome(body).err().as_deref(), why);
    }

    fn pr(number: u64) -> PrRow {
        PrRow {
            check_jobs: None,
            checks_cut: None,
            decor: None,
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
            gated: None,
            failing: None,
            decision: None,
            head: None,
            busy: None,
            group: None,
            via: None,
            bots: None,
            silenced: None,
            reapproval: None,
            review: None,
            change: Vec::new(),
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
    #[case::busy_workspace_holds_the_changes(PrRow { decision: Some("CHANGES_REQUESTED".to_owned()), busy: Some(true), ..pr(1) }, Stage::Review)]
    #[case::behind_beats_draft(PrRow { merge_state: Some("BEHIND".to_owned()), draft: true, ..pr(1) }, Stage::Behind)]
    #[case::draft(PrRow { draft: true, ..pr(1) }, Stage::Draft)]
    #[case::running(PrRow { ci: Some("pending".to_owned()), ..pr(1) }, Stage::Running)]
    #[case::busy_without_changes_stays_ready(PrRow { busy: Some(true), ..pr(1) }, Stage::Ready)]
    #[case::review_required(PrRow { decision: Some("REVIEW_REQUIRED".to_owned()), ..pr(1) }, Stage::Review)]
    #[case::blocked(PrRow { merge_state: Some("BLOCKED".to_owned()), ..pr(1) }, Stage::Review)]
    #[case::gated_waits_for_review(PrRow { gated: Some(true), ..pr(1) }, Stage::Review)]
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
            review_env: None,
            columns: Vec::new(),
            note: None,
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
            review_env: None,
            columns: Vec::new(),
            note: None,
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

    #[rstest]
    #[case::folded_takes_the_worst_stage(&[], vec![(Stage::Failing, vec![(1, true)]), (Stage::Ready, vec![(5, false)])])]
    #[case::expanded_shows_every_layer(&["https://example.test/1"], vec![(Stage::Failing, vec![(1, false), (2, false)]), (Stage::Ready, vec![(5, false)])])]
    fn a_stack_lists_as_one_row_until_it_is_expanded(
        #[case] expanded: &[&str],
        #[case] want: Vec<(Stage, Vec<(u64, bool)>)>,
    ) {
        let list = Prs {
            kind: "prs".to_owned(),
            at: 0,
            review_env: None,
            columns: Vec::new(),
            note: None,
            rows: vec![
                on(5, "solo", "main"),
                PrRow {
                    ci: Some("failure".to_owned()),
                    ..on(2, "b", "a")
                },
                on(1, "a", "main"),
            ],
        };
        let expanded = expanded.iter().map(|url| (*url).to_owned()).collect();

        let got: Vec<(Stage, Vec<(u64, bool)>)> = listing(&list, &expanded)
            .into_iter()
            .map(|(stage, entries)| {
                let rows = entries
                    .iter()
                    .map(|entry| (entry.row.number, entry.folded))
                    .collect();
                (stage, rows)
            })
            .collect();

        assert_eq!(got, want);
    }

    #[test]
    fn a_shared_head_branch_links_nothing() {
        let list = Prs {
            kind: "prs".to_owned(),
            at: 0,
            review_env: None,
            columns: Vec::new(),
            note: None,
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
