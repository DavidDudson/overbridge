//! The focus item: until it lands, only its chain is started or thawed, unless the whole chain is stuck.

use std::collections::BTreeSet;

use crate::plan::{Ground, Limits, ground};
use crate::{Armada, Item, Status};

/// The focus and everything it waits on, directly or not. Empty without a focus still to land.
#[must_use]
pub fn chain(armada: &Armada) -> BTreeSet<String> {
    let focus = armada
        .focus
        .as_deref()
        .and_then(|key| armada.item(key))
        .filter(|item| !item.status.landed());
    let mut seen: BTreeSet<String> = focus.map(Item::key).into_iter().collect();
    let mut left: Vec<&Item> = focus.into_iter().collect();

    while let Some(item) = left.pop() {
        for blocker in item.after.iter().filter_map(|after| armada.item(after)) {
            if seen.insert(blocker.key()) {
                left.push(blocker);
            }
        }
    }

    seen
}

/// Why nothing in the chain can move: the stalled, blocked and waiting items. `None` while any can, or with no focus.
#[must_use]
pub fn stuck(armada: &Armada, limits: Limits<'_>) -> Option<Vec<String>> {
    let chain = chain(armada);
    let unlanded = || {
        armada
            .items
            .iter()
            .filter(|item| chain.contains(&item.key()) && !item.status.landed())
    };
    // a start backing off, or with no free slot, still moves
    let moves = |item: &Item| match item.status {
        Status::Running | Status::PrOpen => !item.waiting,
        Status::Pending => ground(armada, item, limits) != Ground::Blocked,
        Status::Merged | Status::Dropped | Status::Stalled => false,
    };

    if chain.is_empty() || unlanded().any(moves) {
        return None;
    }

    Some(
        unlanded()
            .filter_map(|item| match (item.status, item.held) {
                (Status::Stalled, _) => Some(format!("{} stalled", item.key())),
                (_, true) => Some(format!("{} blocked", item.key())),
                (_, false) if item.waiting => Some(format!("{} waiting", item.key())),
                (_, false) => None,
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::testing::{armada, put};
    use crate::{Mode, Stacking};

    const ITEMS: &[(&str, &[&str])] = &[("1", &[]), ("2", &["1"]), ("3", &["2"]), ("4", &[])];

    fn focused(focus: &str, states: &[(&str, Status)]) -> Armada {
        let mut fleet = armada(Mode::Merge, ITEMS);
        fleet.focus = Some(format!("app#{focus}"));
        for (id, status) in states {
            put(&mut fleet, id, *status);
        }

        fleet
    }

    #[rstest]
    #[case::itself_and_every_blocker("3", &[], &["app#1", "app#2", "app#3"])]
    #[case::a_leaf("4", &[], &["app#4"])]
    #[case::a_landed_focus_holds_nothing("2", &[("2", Status::Merged)], &[])]
    #[case::an_unknown_focus_holds_nothing("9", &[], &[])]
    fn the_chain_is_the_focus_and_what_it_waits_on(
        #[case] focus: &str,
        #[case] states: &[(&str, Status)],
        #[case] want: &[&str],
    ) {
        let got: Vec<String> = chain(&focused(focus, states)).into_iter().collect();

        assert_eq!(got, want);
    }

    #[rstest]
    #[case::ready(&[], None)]
    #[case::running(&[("1", Status::Running)], None)]
    #[case::waiting_for_its_merge(&[("1", Status::PrOpen)], None)]
    #[case::its_root_stalled(&[("1", Status::Stalled)], Some(vec!["app#1 stalled"]))]
    fn a_chain_is_stuck_only_when_nothing_in_it_can_move(
        #[case] states: &[(&str, Status)],
        #[case] want: Option<Vec<&str>>,
    ) {
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: 4,
            open: usize::MAX,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        let got = stuck(&focused("3", states), limits);

        assert_eq!(
            got,
            want.map(|why| why.into_iter().map(str::to_owned).collect())
        );
    }

    #[rstest]
    #[case::its_agent(Status::Running)]
    #[case::its_pr_workspace(Status::PrOpen)]
    fn a_chain_waiting_on_a_person_is_stuck(#[case] status: Status) {
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: 4,
            open: usize::MAX,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };
        let mut fleet = focused("3", &[("1", status)]);

        if let Some(item) = fleet.item_mut("app#1") {
            item.waiting = true;
        }

        assert_eq!(
            stuck(&fleet, limits),
            Some(vec!["app#1 waiting".to_owned()])
        );
    }
}
