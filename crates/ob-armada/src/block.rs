//! An agent found that its item waits on another.

use std::fmt;

use crate::plan::{Ground, Limits, ground};
use crate::{Armada, Fault, Status, check};

/// Why a block is not recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockRefusal {
    Unknown(String),
    /// Nothing to wait for: the item can go ahead, on this branch when it has one.
    Free(Option<String>),
    List(Fault),
}

impl fmt::Display for BlockRefusal {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown(key) => write!(out, "{key} is not in the armada"),
            Self::Free(None) => out.write_str(
                "that blocker no longer holds you back, so you are not blocked: update from the default branch and carry on",
            ),
            Self::Free(Some(branch)) => write!(
                out,
                "that blocker has a PR up, so you are not blocked: rebase onto origin/{branch} and carry on"
            ),
            Self::List(fault) => fault.fmt(out),
        }
    }
}

impl std::error::Error for BlockRefusal {}

/// Record that `key` waits on `on` and put it back in the queue, held.
///
/// # Errors
/// A [`BlockRefusal`], leaving `armada` unchanged.
pub fn block(
    armada: &mut Armada,
    key: &str,
    on: &str,
    limits: Limits<'_>,
) -> Result<(), BlockRefusal> {
    let mut next = armada.clone();

    if next.item(on).is_none() {
        return Err(BlockRefusal::Unknown(on.to_owned()));
    }
    let item = next
        .item_mut(key)
        .ok_or_else(|| BlockRefusal::Unknown(key.to_owned()))?;

    if !item.after.iter().any(|after| after == on) {
        item.after.push(on.to_owned());
    }
    if let Some(blocker) = next.item_mut(on)
        && blocker.status == Status::Pending
        && blocker.workspace.is_none()
        && blocker.follows.iter().any(|filer| filer == key)
    {
        blocker.after.retain(|after| after != key);
        blocker.follows.retain(|filer| filer != key);
    }
    check(&next).map_err(BlockRefusal::List)?;
    match next.item(key).map(|item| ground(&next, item, limits)) {
        Some(Ground::Default) => return Err(BlockRefusal::Free(None)),
        Some(Ground::On(base)) => return Err(BlockRefusal::Free(Some(base.branch))),
        Some(Ground::Blocked) | None => {}
    }
    if let Some(item) = next.item_mut(key) {
        item.status = Status::Pending;
        item.held = true;
        item.frozen = false;
        item.waiting = false;
        item.blocks = item.blocks.saturating_add(1);
    }
    *armada = next;

    Ok(())
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::testing::{armada, put};
    use crate::{Mode, Stacking};

    #[test]
    fn a_filer_can_block_on_the_ticket_it_filed() {
        let mut fleet = armada(Mode::Merge, &[("1", &[]), ("2", &["1"])]);
        put(&mut fleet, "1", Status::Running);
        if let Some(filed) = fleet.item_mut("app#2") {
            filed.follows = vec!["app#1".to_owned()];
            filed.after = vec!["app#1".to_owned()];
        }
        let repo = |_: &str| (Stacking::Branch, 0);
        let limits = Limits {
            max_parallel: 4,
            open: usize::MAX,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        assert_eq!(block(&mut fleet, "app#1", "app#2", limits), Ok(()));
        assert_eq!(fleet.item("app#2").map(|item| item.after.len()), Some(0));
    }

    #[rstest]
    #[case::queued_and_held(Mode::Merge, "app#2", Status::PrOpen, None)]
    #[case::outside(
        Mode::Merge,
        "app#9",
        Status::Running,
        Some("app#9 is not in the armada")
    )]
    #[case::cycle(
        Mode::Merge,
        "app#3",
        Status::Running,
        Some("these wait on each other: app#1, app#3")
    )]
    #[case::already_usable(
        Mode::Pr,
        "app#2",
        Status::PrOpen,
        Some(
            "that blocker has a PR up, so you are not blocked: rebase onto origin/b2 and carry on"
        )
    )]
    fn blocks_only_on_what_holds_it(
        #[case] mode: Mode,
        #[case] on: &str,
        #[case] other: Status,
        #[case] refusal: Option<&str>,
    ) {
        let mut fleet = armada(mode, &[("1", &[]), ("2", &[]), ("3", &["1"])]);
        put(&mut fleet, "1", Status::Running);
        put(&mut fleet, "2", other);
        let repo = |_: &str| (Stacking::Branch, 0);
        let limits = Limits {
            max_parallel: 4,
            open: usize::MAX,
            now_ms: 0,
            freezes: false,
            repo: &repo,
            class: &|_| 0,
        };

        let found = block(&mut fleet, "app#1", on, limits).err();

        assert_eq!(found.map(|why| why.to_string()).as_deref(), refusal);
        assert_eq!(
            fleet
                .item("app#1")
                .map(|item| (item.held, item.after.len())),
            Some(if refusal.is_none() {
                (true, 1)
            } else {
                (false, 0)
            })
        );
    }
}
