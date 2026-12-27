//! The loop queue: one armada whose items wait on nothing, with its own number at once.

use crate::{Armada, Item, Mode, Status};

/// The name of the loop's armada.
pub const LOOP: &str = "loop";

/// The most items a loop runs at once.
pub const MOST_AT_ONCE: u32 = 3;

/// The loop that starts `items`, `at_once` at a time, carrying over what `held` already started.
/// Items still pending in `held` are replaced by `items`, and landed ones are forgotten.
#[must_use]
pub fn refill(held: Option<&Armada>, items: &[Item], at_once: u32) -> Armada {
    let started: Vec<Item> = held
        .into_iter()
        .flat_map(|armada| &armada.items)
        .filter(|item| item.status != Status::Pending && !item.status.landed())
        .cloned()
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
        focus: None,
        at_once: Some(at_once),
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
    }
}
