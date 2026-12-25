//! Move items on from what GitHub and the workspaces say.

use crate::{Armada, Item, Status};

/// Where a PR is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrState {
    Open,
    Merged,
    Closed,
}

/// What one read found of one item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fact {
    Pr {
        number: u64,
        state: PrState,
        head: String,
    },
    /// No PR, and the issue is closed: as completed, or not.
    IssueClosed { completed: bool },
    /// No PR, and the workspace working on it is gone.
    WorkspaceGone,
    /// Whether the workspace of a held item is iceboxed.
    Iceboxed(bool),
}

/// Apply `facts`, keyed by item: a line for each item that changed status.
pub fn observe(armada: &mut Armada, facts: &[(String, Fact)]) -> Vec<String> {
    let mut lines = Vec::new();

    for (key, fact) in facts {
        let Some(item) = armada.item_mut(key) else {
            continue;
        };
        let before = item.status;

        apply(item, fact);
        if item.status != before {
            let why = item
                .why
                .as_ref()
                .map_or_else(String::new, |why| format!(": {why}"));

            lines.push(format!("{key} is {}{why}", item.status.word()));
        }
    }

    lines
}

fn apply(item: &mut Item, fact: &Fact) {
    if item.status == Status::Merged {
        return;
    }
    match fact {
        Fact::Pr {
            number,
            state,
            head,
        } => {
            if *state == PrState::Closed && item.given_up == Some(*number) {
                return;
            }
            item.pr = Some(*number);
            item.tip = Some(head.clone());
            match state {
                PrState::Merged => {
                    item.held = false;
                    settle(item, Status::Merged);
                }
                // a held item's draft stays queued until it is thawed
                PrState::Open if !item.held => settle(item, Status::PrOpen),
                PrState::Open => {}
                PrState::Closed => stall(item, "its PR was closed without merging"),
            }
        }
        Fact::IssueClosed { completed: true } => settle(item, Status::Dropped),
        Fact::IssueClosed { completed: false } => {
            stall(item, "its issue was closed as not planned");
        }
        Fact::Iceboxed(true) => item.frozen = item.held,
        Fact::Iceboxed(false) => {
            if item.held && item.frozen {
                item.held = false;
                item.frozen = false;
                settle(item, Status::Running);
            }
        }
        Fact::WorkspaceGone => {
            if item.status == Status::Running || item.held {
                item.held = false;
                item.workspace = None;
                stall(item, "its workspace was removed before it opened a PR");
            }
        }
    }
}

fn settle(item: &mut Item, status: Status) {
    item.status = status;
    item.why = None;
}

fn stall(item: &mut Item, why: &str) {
    item.status = Status::Stalled;
    item.why = Some(why.to_owned());
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::Mode;
    use crate::testing::{armada, put};

    fn pr(state: PrState) -> Fact {
        Fact::Pr {
            number: 7,
            state,
            head: "abc".to_owned(),
        }
    }

    #[rstest]
    #[case::opened(Status::Running, false, pr(PrState::Open), Status::PrOpen)]
    #[case::merged(Status::PrOpen, false, pr(PrState::Merged), Status::Merged)]
    #[case::closed(Status::PrOpen, false, pr(PrState::Closed), Status::Stalled)]
    #[case::reopened(Status::Stalled, false, pr(PrState::Open), Status::PrOpen)]
    #[case::held_draft_stays_queued(Status::Pending, true, pr(PrState::Open), Status::Pending)]
    #[case::held_merged(Status::Pending, true, pr(PrState::Merged), Status::Merged)]
    #[case::merged_is_final(Status::Merged, false, pr(PrState::Closed), Status::Merged)]
    #[case::done_without_a_pr(Status::Running, false, Fact::IssueClosed { completed: true }, Status::Dropped)]
    #[case::not_planned(Status::Pending, false, Fact::IssueClosed { completed: false }, Status::Stalled)]
    #[case::removed(Status::Running, false, Fact::WorkspaceGone, Status::Stalled)]
    #[case::removed_after_its_pr(Status::PrOpen, false, Fact::WorkspaceGone, Status::PrOpen)]
    fn a_fact_moves_the_item(
        #[case] from: Status,
        #[case] held: bool,
        #[case] fact: Fact,
        #[case] want: Status,
    ) {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        put(&mut fleet, "1", from);
        if let Some(item) = fleet.item_mut("app#1") {
            item.held = held;
        }

        observe(&mut fleet, &[("app#1".to_owned(), fact)]);

        assert_eq!(fleet.item("app#1").map(|item| item.status), Some(want));
    }

    #[rstest]
    #[case::seen_frozen_then_woken(&[true, false], Status::Running)]
    #[case::not_frozen_yet(&[false], Status::Pending)]
    fn a_held_item_woken_by_something_else_runs_again(
        #[case] iceboxed: &[bool],
        #[case] want: Status,
    ) {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        if let Some(item) = fleet.item_mut("app#1") {
            item.held = true;
        }

        for seen in iceboxed {
            observe(&mut fleet, &[("app#1".to_owned(), Fact::Iceboxed(*seen))]);
        }

        assert_eq!(fleet.item("app#1").map(|item| item.status), Some(want));
    }

    #[test]
    fn the_pr_a_retry_gave_up_on_stalls_nothing() {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        if let Some(item) = fleet.item_mut("app#1") {
            item.given_up = Some(7);
        }

        observe(&mut fleet, &[("app#1".to_owned(), pr(PrState::Closed))]);

        assert_eq!(
            fleet.item("app#1").map(|item| item.status),
            Some(Status::Pending)
        );
    }
}
