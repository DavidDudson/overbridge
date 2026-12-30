//! Move items on from what GitHub and the workspaces say.

use crate::{Armada, Item, Shelf, Status};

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
    /// Its PR merged into `base`, and the change is not on the default branch: `stranded` when it never will be.
    Aside {
        number: u64,
        head: String,
        base: String,
        stranded: bool,
    },
    /// No PR, and the issue is closed: as completed, or not.
    IssueClosed { completed: bool },
    /// No PR, and the workspace working on it is gone.
    WorkspaceGone,
    /// Whether the workspace of a held item is iceboxed.
    Iceboxed(bool),
    /// Whether the workspace of an item not held waits on the user or is iceboxed.
    Waiting(bool),
    /// Whether the workspace is iceboxed by its armada's pause.
    Shelved(bool),
    /// An agent runs in a workspace that is not iceboxed.
    Awake,
}

/// Apply `facts`, keyed by item: a line for each item that changed status.
pub fn observe(armada: &mut Armada, facts: &[(String, Fact)]) -> Vec<String> {
    let mut lines = Vec::new();

    let paused = armada.paused;

    for (key, fact) in facts {
        if let Fact::Shelved(shelved) = fact {
            if let Some(item) = armada.item_mut(key) {
                item.shelf = shelf_after(item.shelf, (*shelved, paused));
            }
            continue;
        }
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
    if let Some(key) = armada.focus.take_if(|key| {
        armada
            .items
            .iter()
            .any(|item| item.key() == *key && item.status.landed())
    }) {
        lines.push(format!("{key} landed, so it is no longer the focus"));
    }

    lines
}

/// What a read of the workspace's icebox makes of `shelf`.
const fn shelf_after(shelf: Option<Shelf>, (shelved, paused): (bool, bool)) -> Option<Shelf> {
    match (shelved, shelf) {
        (false, Some(Shelf::Frozen | Shelf::Woken)) if paused => Some(Shelf::Woken),
        // only a resume clears it, so one that died half way is planned again
        (true, _) | (false, Some(Shelf::Frozen)) => Some(Shelf::Frozen),
        (false, Some(Shelf::Woken) | None) => None,
        (false, asked @ Some(Shelf::Asked(_))) => asked,
    }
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
        Fact::Aside {
            number,
            head,
            base,
            stranded,
        } => {
            if item.given_up == Some(*number) {
                return;
            }
            item.pr = Some(*number);
            item.tip = Some(head.clone());
            item.held = false;
            item.base = None;
            if *stranded {
                stall(
                    item,
                    &format!(
                        "its PR merged into `{base}`, which will not carry it to the default branch"
                    ),
                );
            } else {
                settle(item, Status::PrOpen);
            }
            item.merged_into = Some(base.clone());
        }
        Fact::IssueClosed { completed: true } => settle(item, Status::Dropped),
        Fact::IssueClosed { completed: false } => {
            stall(item, "its issue was closed as not planned");
        }
        Fact::Iceboxed(true) => item.frozen = item.held,
        Fact::Iceboxed(false) => {
            if item.held && item.frozen {
                item.waiting = false;
                item.held = false;
                item.frozen = false;
                settle(item, Status::Running);
            }
        }
        Fact::Waiting(waiting) => item.waiting = *waiting,
        // the pause is applied before the item's own facts
        Fact::Shelved(_) => {}
        // thawed by hand, so no resume is owed
        Fact::Awake => {
            if item.shelf == Some(Shelf::Frozen) {
                item.shelf = None;
            }
        }
        Fact::WorkspaceGone => {
            item.waiting = false;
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
    item.merged_into = None;
    item.why = None;
}

fn stall(item: &mut Item, why: &str) {
    item.status = Status::Stalled;
    item.merged_into = None;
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

    fn aside(stranded: bool) -> Fact {
        Fact::Aside {
            number: 7,
            head: "abc".to_owned(),
            base: "parent".to_owned(),
            stranded,
        }
    }

    #[rstest]
    #[case::frozen_by_the_pause(None, true, true, Some(Shelf::Frozen))]
    #[case::thawed_by_hand_while_paused(Some(Shelf::Frozen), false, true, Some(Shelf::Woken))]
    #[case::stays_woken(Some(Shelf::Woken), false, true, Some(Shelf::Woken))]
    #[case::gone_once_resumed(Some(Shelf::Woken), false, false, None)]
    #[case::a_resume_not_yet_done_stays(Some(Shelf::Frozen), false, false, Some(Shelf::Frozen))]
    #[case::asked_waits_for_its_freeze(Some(Shelf::Asked(5)), false, true, Some(Shelf::Asked(5)))]
    #[case::an_iceboxed_one_of_another_kind(None, false, true, None)]
    fn the_shelf_follows_the_icebox(
        #[case] was: Option<Shelf>,
        #[case] shelved: bool,
        #[case] paused: bool,
        #[case] want: Option<Shelf>,
    ) {
        assert_eq!(shelf_after(was, (shelved, paused)), want);
    }

    #[test]
    fn a_frozen_item_thawed_by_hand_is_no_longer_shelved() {
        let mut fleet = armada(Mode::Pr, &[("1", &[])]);
        fleet.items[0].shelf = Some(Shelf::Frozen);

        observe(&mut fleet, &[("app#1".to_owned(), Fact::Awake)]);

        assert_eq!(fleet.items[0].shelf, None);
    }

    #[rstest]
    #[case::parent_still_open(false, Status::PrOpen)]
    #[case::parent_already_landed(true, Status::Stalled)]
    fn a_merge_into_another_branch_is_not_landed(#[case] stranded: bool, #[case] want: Status) {
        let mut fleet = armada(Mode::Pr, &[("1", &[])]);
        put(&mut fleet, "1", Status::PrOpen);

        observe(&mut fleet, &[("app#1".to_owned(), aside(stranded))]);

        let item = fleet.item("app#1").unwrap();
        assert_eq!(
            (item.status, item.merged_into.as_deref()),
            (want, Some("parent"))
        );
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

    #[rstest]
    #[case::open(PrState::Open, Some("app#1"))]
    #[case::landed(PrState::Merged, None)]
    fn a_landed_focus_is_cleared(#[case] state: PrState, #[case] want: Option<&str>) {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        put(&mut fleet, "1", Status::Running);
        fleet.focus = Some("app#1".to_owned());

        observe(&mut fleet, &[("app#1".to_owned(), pr(state))]);

        assert_eq!(fleet.focus.as_deref(), want);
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
