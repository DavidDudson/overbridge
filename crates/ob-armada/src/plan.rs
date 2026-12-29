//! What to do next: start and thaw what is unblocked, and keep dependent PRs on their blockers.

use crate::focus::{chain as focus_chain, stuck};
use crate::{Armada, Base, Item, Linked, Mode, Shelf, Stacking, Status};

/// The limits one pass works under.
#[derive(Clone, Copy)]
pub struct Limits<'repo> {
    /// The most items with an agent working at once.
    pub max_parallel: usize,
    /// How many more items the machine takes now.
    pub open: usize,
    /// The time, in ms since the epoch: an item backing off waits for its own.
    pub now_ms: u64,
    /// Whether a pause also stops the work in flight.
    pub freezes: bool,
    /// A repo's stacking and its most layers, `0` for no cap.
    pub repo: &'repo dyn Fn(&str) -> (Stacking, u32),
    /// An item's place among the ready ones, lower first: its ticket priority, then closeness to
    /// shipping.
    pub class: &'repo dyn Fn(&Item) -> usize,
}

impl std::fmt::Debug for Limits<'_> {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.debug_struct("Limits")
            .field("max_parallel", &self.max_parallel)
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

/// One thing to do. The caller records what succeeded on the item, so the next pass does not repeat it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Open a workspace for `key`, on `base` when it has one, else on the default branch.
    Start { key: String, base: Option<Base> },
    /// Wake the frozen workspace of `key`.
    Thaw { key: String, base: Option<Base> },
    /// Stop the workspace of `key` for the pause.
    Freeze { key: String },
    /// Carry on the workspace of `key` the pause stopped.
    Resume { key: String },
    /// Link these PRs, bottom first, into a GitHub stack.
    Link { key: String, prs: Vec<u64> },
    /// The blocker in `from` landed: move `key` onto the default branch.
    Retarget { key: String, from: Base },
    /// The blocker of `key` has new commits.
    Moved { key: String, to: Base },
}

/// Whether an item can go ahead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ground {
    Blocked,
    /// From the default branch.
    Default,
    /// On an unmerged blocker's branch.
    On(Base),
}

impl Ground {
    fn base(self) -> Option<Base> {
        match self {
            Self::On(base) => Some(base),
            Self::Blocked | Self::Default => None,
        }
    }
}

/// Everything to do now. A paused armada starts and thaws nothing. It freezes the work in flight where
/// pauses do that, and else still keeps open work in step.
#[must_use]
pub fn plan(armada: &Armada, limits: Limits<'_>) -> Vec<Action> {
    if armada.paused && limits.freezes {
        return armada
            .items
            .iter()
            .filter(|item| matches!(item.status, Status::Running | Status::PrOpen))
            .filter(|item| item.workspace.is_some())
            .filter(|item| matches!(item.shelf, None | Some(Shelf::Asked(_))))
            .map(|item| Action::Freeze { key: item.key() })
            .collect();
    }
    let mut actions: Vec<Action> = armada
        .items
        .iter()
        .filter_map(|item| follow(armada, item, limits))
        .collect();

    if armada.paused {
        return actions;
    }
    let working = armada
        .items
        .iter()
        .filter(|item| item.status == Status::Running && item.shelf != Some(Shelf::Frozen))
        .filter(|item| armada.at_once.is_none() || !item.waiting)
        .count();
    // a stuck focus holds nothing back, so the slots are not wasted
    let held_to = stuck(armada, limits)
        .is_none()
        .then(|| focus_chain(armada))
        .filter(|chain| !chain.is_empty());
    let ready = by_class(armada, limits)
        .filter(|item| item.status == Status::Pending && item.shelf.is_none())
        .filter(|item| {
            held_to
                .as_ref()
                .is_none_or(|chain| chain.contains(&item.key()))
        })
        .filter(|item| item.retry_at.is_none_or(|at| at <= limits.now_ms))
        .filter_map(|item| {
            let ground = ground(armada, item, limits);

            if ground == Ground::Blocked {
                return None;
            }
            let (key, base) = (item.key(), ground.base());

            Some(if item.workspace.is_some() {
                Action::Thaw { key, base }
            } else {
                Action::Start { key, base }
            })
        });

    let at_once = armada
        .at_once
        .and_then(|most| usize::try_from(most).ok())
        .unwrap_or(usize::MAX);
    let free = limits
        .max_parallel
        .min(at_once)
        .saturating_sub(working)
        .min(limits.open);
    // one only asked to wrap up never stopped, so it takes no place
    actions.extend(
        armada
            .items
            .iter()
            .filter(|item| matches!(item.shelf, Some(Shelf::Asked(_))))
            .map(|item| Action::Resume { key: item.key() }),
    );
    // work already begun carries on before new work starts
    let frozen = by_class(armada, limits)
        .filter(|item| item.shelf == Some(Shelf::Frozen))
        .filter(|item| {
            item.status.landed()
                || held_to
                    .as_ref()
                    .is_none_or(|chain| chain.contains(&item.key()))
        })
        .map(|item| Action::Resume { key: item.key() });

    actions.extend(frozen.chain(ready).take(free));

    actions
}

/// Where `armada` goes among others of its priority, lower first: the frozen item closest to
/// shipping (`behind`), then the fewest items left to land.
#[must_use]
pub fn standing(armada: &Armada, behind: impl Fn(&Item) -> u32) -> (u32, usize) {
    let resume = armada
        .items
        .iter()
        .filter(|item| item.shelf == Some(Shelf::Frozen))
        .map(behind)
        .min()
        .unwrap_or(u32::MAX);

    (resume, armada.open_keys().len())
}

/// The items in the order their tickets ask, ties in list order.
fn by_class<'armada>(
    armada: &'armada Armada,
    limits: Limits<'_>,
) -> impl Iterator<Item = &'armada Item> {
    let mut items: Vec<&Item> = armada.items.iter().collect();
    items.sort_by_cached_key(|item| (limits.class)(item));

    items.into_iter()
}

/// Where `item` would go from, if anywhere.
pub(crate) fn ground(armada: &Armada, item: &Item, limits: Limits<'_>) -> Ground {
    let (stacking, max_depth) = (limits.repo)(&item.repo);
    let stacks = armada.mode == Mode::Pr && stacking != Stacking::Off;
    let mut open = Vec::new();

    for after in &item.after {
        let Some(blocker) = armada.item(after) else {
            return Ground::Blocked;
        };

        if blocker.status.landed() {
            continue;
        }
        // a merged branch is nothing to build on
        if !stacks || blocker.status != Status::PrOpen || blocker.merged_into.is_some() {
            return Ground::Blocked;
        }
        // another repo's PR unblocks but can never be a base
        if blocker.repo == item.repo {
            open.push(blocker);
        }
    }
    match open.as_slice() {
        [] => Ground::Default,
        [parent] => {
            let layers = chain(armada, parent).len().saturating_add(1);
            let capped = max_depth > 0 && layers > usize::try_from(max_depth).unwrap_or(usize::MAX);

            match (&parent.branch, capped) {
                (Some(branch), false) => Ground::On(Base {
                    parent: parent.key(),
                    branch: branch.clone(),
                    tip: parent.tip.clone(),
                }),
                (Some(_) | None, _) => Ground::Blocked,
            }
        }
        [_, _, ..] => Ground::Blocked,
    }
}

/// `top` and the unlanded items it is built on, bottom first.
fn chain<'armada>(armada: &'armada Armada, top: &'armada Item) -> Vec<&'armada Item> {
    let mut layers = vec![top];
    let mut at = top;

    while let Some(parent) = at
        .base
        .as_ref()
        .and_then(|base| armada.item(&base.parent))
        .filter(|parent| !parent.status.landed() && layers.len() < armada.items.len())
    {
        layers.push(parent);
        at = parent;
    }
    layers.reverse();

    layers
}

/// What keeps an already based item in step with its blocker.
fn follow(armada: &Armada, item: &Item, limits: Limits<'_>) -> Option<Action> {
    let base = item.base.as_ref()?;

    if !matches!(item.status, Status::Running | Status::PrOpen) {
        return None;
    }
    let parent = armada.item(&base.parent)?;

    if parent.status.landed() {
        return Some(Action::Retarget {
            key: item.key(),
            from: base.clone(),
        });
    }
    if parent.tip.is_some() && parent.tip != base.tip {
        return Some(Action::Moved {
            key: item.key(),
            to: Base {
                tip: parent.tip.clone(),
                ..base.clone()
            },
        });
    }

    link(armada, item, parent, limits)
}

/// Link the chain under `item`. Stacks are linear, so only the first dependent of a PR joins it.
fn link(armada: &Armada, item: &Item, parent: &Item, limits: Limits<'_>) -> Option<Action> {
    let (stacking, _) = (limits.repo)(&item.repo);
    // a parent that is itself an unlinked dependent is a fork, or waits for its own link
    let grounded = parent.base.is_none() || parent.linked == Linked::Yes;
    let done = item.linked != Linked::Untried;

    if stacking != Stacking::GhStack || done || item.status != Status::PrOpen || !grounded {
        return None;
    }
    let on_parent = |other: &&Item| {
        other
            .base
            .as_ref()
            .is_some_and(|base| base.parent == parent.key())
    };
    let taken = armada
        .items
        .iter()
        .filter(on_parent)
        .any(|other| other.linked == Linked::Yes);
    let first = armada
        .items
        .iter()
        .filter(on_parent)
        .find(|other| other.status == Status::PrOpen)
        .is_some_and(|other| other.key() == item.key());

    if taken || !first {
        return None;
    }
    let prs: Vec<u64> = chain(armada, item)
        .iter()
        .filter_map(|layer| layer.pr)
        .collect();

    (prs.len() > 1).then(|| Action::Link {
        key: item.key(),
        prs,
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::testing::{armada, put};

    fn run(fleet: &Armada, stacking: Stacking, max_depth: u32, max_parallel: usize) -> Vec<String> {
        let repo = move |_: &str| (stacking, max_depth);
        let limits = Limits {
            max_parallel,
            open: usize::MAX,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        plan(fleet, limits).iter().map(word).collect()
    }

    fn word(action: &Action) -> String {
        let on = |base: &Option<Base>| {
            base.as_ref()
                .map_or_else(String::new, |base| format!(" on {}", base.branch))
        };

        match action {
            Action::Start { key, base } => format!("start {key}{}", on(base)),
            Action::Thaw { key, base } => format!("thaw {key}{}", on(base)),
            Action::Freeze { key } => format!("freeze {key}"),
            Action::Resume { key } => format!("resume {key}"),
            Action::Link { key, prs } => format!("link {key} {prs:?}"),
            Action::Retarget { key, .. } => format!("retarget {key}"),
            Action::Moved { key, .. } => format!("moved {key}"),
        }
    }

    #[rstest]
    #[case::an_ordinary_armada_counts_a_waiting_item(None, &[])]
    #[case::a_loop_frees_its_place(Some(1), &["start app#2"])]
    fn a_waiting_item(#[case] at_once: Option<u32>, #[case] want: &[&str]) {
        let mut fleet = armada(Mode::Pr, &[("1", &[]), ("2", &[])]);
        put(&mut fleet, "1", Running);
        fleet.at_once = at_once;
        if let Some(item) = fleet.item_mut("app#1") {
            item.waiting = true;
        }

        assert_eq!(run(&fleet, Stacking::Off, 0, 1), want);
    }

    #[test]
    fn a_loop_runs_no_more_than_its_own_number() {
        let mut fleet = armada(Mode::Pr, &[("1", &[]), ("2", &[]), ("3", &[])]);
        fleet.at_once = Some(2);

        assert_eq!(
            run(&fleet, Stacking::Off, 0, 4),
            ["start app#1", "start app#2"]
        );
    }

    #[rstest]
    #[case::backing_off(999, &[])]
    #[case::due(1000, &["start app#1"])]
    fn a_failed_start_waits_for_its_backoff(#[case] now_ms: u64, #[case] want: &[&str]) {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: 4,
            open: 4,
            now_ms,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        if let Some(item) = fleet.item_mut("app#1") {
            item.retry_at = Some(1000);
        }

        assert_eq!(
            plan(&fleet, limits).iter().map(word).collect::<Vec<_>>(),
            want
        );
    }

    const DIAMOND: &[(&str, &[&str])] =
        &[("1", &[]), ("2", &["1"]), ("3", &["1"]), ("4", &["2", "3"])];
    const CHAIN: &[(&str, &[&str])] = &[("1", &[]), ("2", &["1"]), ("3", &["2"])];

    use Status::{Dropped, Merged, PrOpen, Running};

    #[rstest]
    #[case::only_the_root(Mode::Merge, &[], &["start app#1"])]
    #[case::merge_waits_for_the_merge(Mode::Merge, &[("1", PrOpen)], &[])]
    #[case::merge_unblocks(Mode::Merge, &[("1", Merged)], &["start app#2", "start app#3"])]
    #[case::dropped_unblocks(Mode::Merge, &[("1", Dropped)], &["start app#2", "start app#3"])]
    #[case::pr_bases_on_the_blocker(Mode::Pr, &[("1", PrOpen)], &["start app#2 on b1", "start app#3 on b1"])]
    #[case::running_blocks(Mode::Pr, &[("1", Running)], &[])]
    #[case::two_open_blockers_wait(Mode::Pr, &[("1", Merged), ("2", PrOpen), ("3", PrOpen)], &[])]
    #[case::one_open_blocker_is_the_base(Mode::Pr, &[("1", Merged), ("2", Merged), ("3", PrOpen)], &["start app#4 on b3"])]
    fn starts_what_is_unblocked(
        #[case] mode: Mode,
        #[case] states: &[(&str, Status)],
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(mode, DIAMOND);
        for (id, status) in states {
            put(&mut fleet, id, *status);
        }

        assert_eq!(run(&fleet, Stacking::Branch, 0, 4), want);
    }

    #[rstest]
    #[case::only_the_chain("3", &[], &["start app#1"])]
    #[case::an_open_pr_in_it_still_holds("3", &[("1", PrOpen)], &[])]
    #[case::a_stuck_chain_lets_the_rest_run("3", &[("1", Status::Stalled)], &["start app#4"])]
    #[case::a_landed_focus_holds_nothing("1", &[("1", Merged)], &["start app#2", "start app#4"])]
    fn a_focus_holds_the_other_items(
        #[case] focus: &str,
        #[case] states: &[(&str, Status)],
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(
            Mode::Merge,
            &[("1", &[]), ("2", &["1"]), ("3", &["2"]), ("4", &[])],
        );
        fleet.focus = Some(format!("app#{focus}"));
        for (id, status) in states {
            put(&mut fleet, id, *status);
        }

        assert_eq!(run(&fleet, Stacking::Off, 0, 4), want);
    }

    #[rstest]
    #[case::a_full_machine_takes_none(0, &[])]
    #[case::the_machine_takes_one(1, &["start app#2"])]
    #[case::a_roomy_machine_leaves_the_armada_limit(9, &["start app#2", "start app#3"])]
    fn the_machine_caps_what_starts(#[case] open: usize, #[case] want: &[&str]) {
        let mut fleet = armada(Mode::Merge, DIAMOND);
        put(&mut fleet, "1", Merged);
        let repo = |_: &str| (Stacking::Branch, 0);
        let limits = Limits {
            max_parallel: 4,
            open,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        let got: Vec<String> = plan(&fleet, limits).iter().map(word).collect();

        assert_eq!(got, want);
    }

    #[test]
    fn an_armada_closer_to_done_stands_first() {
        let mut resuming = armada(Mode::Merge, &[("1", &[]), ("2", &[]), ("3", &[])]);
        let short = armada(Mode::Merge, &[("1", &[])]);
        let long = armada(Mode::Merge, &[("1", &[]), ("2", &[])]);
        if let Some(item) = resuming.item_mut("app#1") {
            item.shelf = Some(Shelf::Frozen);
        }

        assert!(standing(&resuming, |_| 2) < standing(&short, |_| 6));
        assert!(standing(&short, |_| 6) < standing(&long, |_| 6));
    }

    #[test]
    fn the_ready_ticket_with_the_higher_priority_starts_first() {
        let fleet = armada(Mode::Merge, &[("1", &[]), ("2", &[]), ("3", &[])]);
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: 2,
            open: 2,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|item| usize::from(item.id != "3"),
        };

        let got: Vec<String> = plan(&fleet, limits).iter().map(word).collect();

        assert_eq!(got, ["start app#3", "start app#1"]);
    }

    #[rstest]
    #[case::no_stacking_waits_for_the_merge(Stacking::Off, 0, &[])]
    #[case::depth_cap_waits(Stacking::Branch, 1, &[])]
    #[case::within_the_cap(Stacking::Branch, 2, &["start app#2 on b1"])]
    fn a_repo_can_hold_items_back(
        #[case] stacking: Stacking,
        #[case] max_depth: u32,
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(Mode::Pr, CHAIN);
        put(&mut fleet, "1", PrOpen);

        assert_eq!(run(&fleet, stacking, max_depth, 4), want);
    }

    #[test]
    fn running_items_take_slots_and_a_held_one_is_thawed() {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &[]), ("3", &[])]);
        put(&mut fleet, "1", Running);
        if let Some(item) = fleet.item_mut("app#2") {
            item.workspace = Some("ws-2".to_owned());
            item.held = true;
        }

        assert_eq!(run(&fleet, Stacking::Branch, 0, 2), ["thaw app#2"]);
        fleet.paused = true;
        assert_eq!(run(&fleet, Stacking::Branch, 0, 2), Vec::<String>::new());
    }

    #[rstest]
    #[case::freezes_the_work_in_flight(true, None, None, &["freeze app#1", "freeze app#2"])]
    #[case::an_asked_one_is_looked_at_again(true, Some(Shelf::Asked(1)), None, &["freeze app#1", "freeze app#2"])]
    #[case::a_frozen_one_is_left(true, Some(Shelf::Frozen), None, &["freeze app#2"])]
    #[case::one_woken_by_hand_is_left(true, Some(Shelf::Woken), None, &["freeze app#2"])]
    #[case::resume_takes_frozen_work_before_new(false, Some(Shelf::Frozen), Some(1), &["resume app#1"])]
    #[case::resume_thaws_work_that_landed_while_frozen(false, Some(Shelf::Frozen), Some(1), &["resume app#1"])]
    #[case::resume_counts_no_place_for_an_asked_one(false, Some(Shelf::Asked(1)), Some(2), &["resume app#1", "start app#3"])]
    #[case::a_hand_woken_one_takes_a_place(false, Some(Shelf::Woken), Some(1), &[])]
    fn a_pause_stops_and_a_resume_carries_on(
        #[case] paused: bool,
        #[case] shelf: Option<Shelf>,
        #[case] max_parallel: Option<usize>,
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &[]), ("3", &[])]);
        put(&mut fleet, "1", Running);
        put(&mut fleet, "2", PrOpen);
        fleet.paused = paused;
        if let Some(item) = fleet.item_mut("app#1") {
            item.shelf = shelf;
        }
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: max_parallel.unwrap_or(4),
            open: 4,
            now_ms: 0,
            freezes: true,
            repo: &repo,
            class: &|_| 0,
        };

        let got: Vec<String> = plan(&fleet, limits).iter().map(word).collect();

        assert_eq!(got, want);
    }

    #[test]
    fn a_resume_thaws_only_the_focus_chain() {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &[])]);
        for id in ["1", "2"] {
            put(&mut fleet, id, Running);
        }
        for item in &mut fleet.items {
            item.shelf = Some(Shelf::Frozen);
        }
        fleet.focus = Some("app#2".to_owned());
        let repo = |_: &str| (Stacking::Off, 0);
        let limits = Limits {
            max_parallel: 4,
            open: 4,
            now_ms: 0,
            freezes: true,
            repo: &repo,
            class: &|_| 0,
        };

        let got: Vec<String> = plan(&fleet, limits).iter().map(word).collect();

        assert_eq!(got, ["resume app#2"]);
    }

    #[rstest]
    #[case::asked(Shelf::Asked(1), None)]
    #[case::woken(Shelf::Woken, None)]
    #[case::frozen(Shelf::Frozen, Some(Shelf::Frozen))]
    fn a_new_pause_keeps_only_what_is_frozen(#[case] shelf: Shelf, #[case] want: Option<Shelf>) {
        let mut fleet = armada(Mode::Merge, &[("1", &[])]);
        for item in &mut fleet.items {
            item.shelf = Some(shelf);
        }

        fleet.set_paused(true);

        assert_eq!(fleet.items.first().and_then(|item| item.shelf), want);
    }

    /// `id` with an open PR, based on `parent`, whose current head it has seen.
    fn based(fleet: &mut Armada, id: &str, parent: &str) {
        put(fleet, id, PrOpen);
        if let Some(item) = fleet.item_mut(&format!("app#{id}")) {
            item.base = Some(Base {
                parent: format!("app#{parent}"),
                branch: format!("b{parent}"),
                tip: Some(format!("t{parent}")),
            });
        }
    }

    #[rstest]
    #[case::links_from_the_bottom(Stacking::GhStack, false, &["link app#2 [1, 2]"])]
    #[case::plain_branches_are_not_linked(Stacking::Branch, false, &[])]
    #[case::a_linked_chain_is_extended(Stacking::GhStack, true, &["link app#3 [1, 2, 3]"])]
    fn links_a_chain_bottom_first(
        #[case] stacking: Stacking,
        #[case] linked: bool,
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(Mode::Pr, CHAIN);
        put(&mut fleet, "1", PrOpen);
        based(&mut fleet, "2", "1");
        based(&mut fleet, "3", "2");
        if let Some(item) = fleet.item_mut("app#2") {
            item.linked = if linked { Linked::Yes } else { Linked::Untried };
        }

        assert_eq!(run(&fleet, stacking, 0, 4), want);
    }

    #[test]
    fn a_second_dependent_of_a_pr_is_not_linked() {
        let mut fleet = armada(Mode::Pr, DIAMOND);
        put(&mut fleet, "1", PrOpen);
        based(&mut fleet, "2", "1");
        based(&mut fleet, "3", "1");

        assert_eq!(run(&fleet, Stacking::GhStack, 0, 0), ["link app#2 [1, 2]"]);
    }

    #[rstest]
    #[case::blocker_landed(Merged, "t1", &["retarget app#2"])]
    #[case::blocker_moved(PrOpen, "newer", &["moved app#2"])]
    fn a_dependent_follows_its_blocker(
        #[case] parent: Status,
        #[case] tip: &str,
        #[case] want: &[&str],
    ) {
        let mut fleet = armada(Mode::Pr, &[("1", &[]), ("2", &["1"])]);
        put(&mut fleet, "1", parent);
        based(&mut fleet, "2", "1");
        if let Some(item) = fleet.item_mut("app#1") {
            item.tip = Some(tip.to_owned());
        }

        assert_eq!(run(&fleet, Stacking::Branch, 0, 4), want);
    }
}
