//! A ticket filed from an armada's workspace joins that armada.

use crate::{Armada, Item, Status, refill};

/// Whether an item of `armada` is worked on in the workspace `ws`.
#[must_use]
pub fn works_in(armada: &Armada, ws: &str) -> bool {
    armada
        .items
        .iter()
        .any(|item| item.workspace.as_deref() == Some(ws))
}

/// `armada` with `filed`, which the workspace `ws` filed under `parent`.
///
/// It waits on the items of `ws`. A sub-item of one of them is part of its work, so it waits on
/// what that item waits on instead: waiting on its own parent would never end. The loop's items
/// wait on nothing. An item already listed changes nothing.
#[must_use]
pub fn follow(armada: &Armada, ws: &str, filed: Item, parent: Option<&str>) -> Armada {
    if armada.item(&filed.key()).is_some() {
        return armada.clone();
    }
    if let Some(at_once) = armada.at_once {
        let queued: Vec<Item> = armada
            .items
            .iter()
            .filter(|item| item.status == Status::Pending && item.workspace.is_none())
            .cloned()
            .chain([filed])
            .collect();

        let filers = armada
            .items
            .iter()
            .filter(|item| item.status.landed() && item.workspace.as_deref() == Some(ws))
            .cloned();
        let next = refill(Some(armada), &queued, at_once);

        return Armada {
            paused: armada.paused,
            focus: armada.focus.clone(),
            items: filers.chain(next.items.iter().cloned()).collect(),
            ..next
        };
    }
    let mut after: Vec<String> = armada
        .items
        .iter()
        .filter(|item| item.workspace.as_deref() == Some(ws))
        .flat_map(|filer| {
            if parent == Some(filer.id.as_str()) && filer.repo == filed.repo {
                filer.after.clone()
            } else {
                vec![filer.key()]
            }
        })
        .collect();

    after.sort();
    after.dedup();

    Armada {
        items: armada
            .items
            .iter()
            .cloned()
            .chain([Item {
                follows: after.clone(),
                after,
                ..filed
            }])
            .collect(),
        ..armada.clone()
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;
    use crate::Mode;
    use crate::testing::{armada, put};

    fn filed(id: &str) -> Item {
        Item {
            repo: "app".to_owned(),
            id: id.to_owned(),
            ..Item::default()
        }
    }

    fn running() -> Armada {
        let mut found = armada(Mode::Merge, &[("1", &[]), ("2", &["1"])]);
        put(&mut found, "1", Status::Merged);
        put(&mut found, "2", Status::Running);

        found
    }

    #[rstest]
    #[case::a_follow_up_waits_on_its_filer(None, &["app#2"])]
    #[case::filed_under_the_epic(Some("9"), &["app#2"])]
    #[case::a_slice_of_its_filer_waits_on_what_the_filer_does(Some("2"), &["app#1"])]
    fn a_filed_item_joins(#[case] parent: Option<&str>, #[case] after: &[&str]) {
        let next = follow(&running(), "ws-2", filed("3"), parent);

        assert_eq!(
            next.item("app#3").map(|item| item.after.clone()),
            Some(after.iter().map(|key| (*key).to_owned()).collect())
        );
    }

    #[test]
    fn an_item_already_listed_is_left_alone() {
        assert_eq!(follow(&running(), "ws-2", filed("1"), None), running());
    }

    #[test]
    fn a_loop_remembers_a_merged_filer_for_its_next_ticket() {
        let mut found = running();
        found.at_once = Some(1);
        put(&mut found, "2", Status::Merged);

        let next = follow(&found, "ws-2", filed("3"), None);
        let last = follow(&next, "ws-2", filed("4"), None);

        assert!(last.item("app#4").is_some() && works_in(&last, "ws-2"));
    }

    #[test]
    fn a_paused_loop_queues_it_behind_the_rest_and_stays_paused() {
        let mut found = running();
        found.at_once = Some(1);
        found.paused = true;
        found.focus = Some("app#2".to_owned());

        let next = follow(&found, "ws-2", filed("3"), None);
        let listed: Vec<(String, Vec<String>)> = next
            .items
            .iter()
            .map(|item| (item.key(), item.after.clone()))
            .collect();

        assert_eq!(
            (next.paused, next.focus.as_deref(), listed),
            (
                true,
                Some("app#2"),
                vec![
                    ("app#2".to_owned(), vec!["app#1".to_owned()]),
                    ("app#3".to_owned(), vec![]),
                ]
            )
        );
    }
}
