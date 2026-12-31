//! The loop queue: one armada whose items wait on nothing, with its own number at once.

use crate::{Armada, Item, Mode, Status};

/// The name of the loop's armada.
pub const LOOP: &str = "loop";

/// The most items a loop runs at once.
pub const MOST_AT_ONCE: u32 = 3;

/// Puts back an item whose start finished after a new loop list dropped it.
pub fn keep_started(armada: &mut Armada, item: &Item) {
    if armada.at_once.is_some() && armada.item_mut(&item.key()).is_none() {
        armada.items.push(item.clone());
    }
}

/// The loop that starts `items`, `at_once` at a time, carrying over what `held` already started.
///
/// Items never started in `held` are replaced by `items`, landed ones are forgotten, and a
/// stalled one listed again is tried again.
#[must_use]
pub fn refill(held: Option<&Armada>, items: &[Item], at_once: u32) -> Armada {
    let started: Vec<Item> = held
        .into_iter()
        .flat_map(|armada| &armada.items)
        .filter(|item| item.status != Status::Pending || item.workspace.is_some())
        .filter(|item| !item.status.landed())
        .cloned()
        .map(|mut item| {
            let key = item.key();

            if item.status == Status::Stalled && items.iter().any(|picked| picked.key() == key) {
                item.retry();
            }

            item
        })
        .collect();
    let fresh = items.iter().enumerate().filter(|(index, item)| {
        let key = item.key();

        started
            .iter()
            .chain(items.iter().take(*index))
            .all(|other| other.key() != key)
    });
    let queued: Vec<Item> = fresh.map(|(_, item)| item.clone()).collect();

    Armada {
        name: LOOP.to_owned(),
        mode: Mode::Pr,
        paused: false,
        // message ids carry it, so a reused one would never be delivered
        pauses: held.map_or(0, |armada| armada.pauses),
        focus: None,
        at_once: Some(at_once),
        priority: held.and_then(|armada| armada.priority),
        created_at: None,
        closed_at: None,
        workspaces: held.map_or_else(Default::default, |armada| armada.workspaces.clone()),
        items: started.into_iter().chain(queued).collect(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::testing::{armada, put};

    #[test]
    fn a_refill_keeps_started_items_and_replaces_the_rest() {
        let mut held = armada(Mode::Pr, &[("1", &[]), ("2", &[]), ("3", &[])]);
        put(&mut held, "1", Status::Merged);
        put(&mut held, "2", Status::Running);
        let listed = armada(Mode::Pr, &[("2", &[]), ("4", &[]), ("4", &[])]).items;

        held.workspaces.insert("landed".to_owned());

        let found = refill(Some(&held), &listed, 2);

        let items: Vec<(String, Status)> = found
            .items
            .iter()
            .map(|item| (item.key(), item.status))
            .collect();
        assert_eq!(
            items,
            [
                ("app#2".to_owned(), Status::Running),
                ("app#4".to_owned(), Status::Pending)
            ]
        );
        assert_eq!((found.name.as_str(), found.at_once), ("loop", Some(2)));
        assert!(found.workspaces.contains("landed"));
    }

    #[test]
    fn a_refill_keeps_a_blocked_item_and_retries_a_stalled_one() {
        let mut held = armada(Mode::Pr, &[("1", &[]), ("2", &[])]);
        put(&mut held, "2", Status::Stalled);
        if let Some(item) = held.item_mut("app#1") {
            item.held = true;
            item.workspace = Some("ws1".to_owned());
        }
        let listed = armada(Mode::Pr, &[("2", &[])]).items;

        let found = refill(Some(&held), &listed, 1);

        let items: Vec<(String, Status, Option<String>)> = found
            .items
            .into_iter()
            .map(|item| (item.key(), item.status, item.workspace))
            .collect();
        assert_eq!(
            items,
            [
                ("app#1".to_owned(), Status::Pending, Some("ws1".to_owned())),
                ("app#2".to_owned(), Status::Pending, None)
            ]
        );
    }

    #[test]
    fn a_start_dropped_by_a_new_list_is_put_back_once() {
        let mut held = refill(None, &armada(Mode::Pr, &[("2", &[])]).items, 1);
        let item = armada(Mode::Pr, &[("1", &[])]).items.remove(0);

        keep_started(&mut held, &item);
        keep_started(&mut held, &item);

        let keys: Vec<String> = held.items.iter().map(Item::key).collect();
        assert_eq!(keys, ["app#2", "app#1"]);
    }
}
