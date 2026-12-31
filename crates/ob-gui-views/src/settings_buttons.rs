//! The Top buttons table: a scope's configured buttons in `button-layout` order, and the layout an edit writes.
//! The layout names ids only, so no edit here can change what a button runs.

use ob_proto::gui::ConfigButton;
use serde_json::{Value, json};

use crate::key::plain;

/// The key the table edits, as every repo takes it.
pub(crate) const BUTTON_LAYOUT: &str = "defaults.button-layout";

/// Which side of the lineage chips a button sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonSide {
    Left,
    Right,
}

/// Whether a button on the same side sits before it, and after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ButtonMoves {
    pub left: bool,
    pub right: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ButtonItem {
    pub id: String,
    pub label: String,
    /// What a press does, and where the window shows it.
    pub detail: &'static str,
    pub on: bool,
    /// Whether the workspace header draws it; one without a `status` is only in the ⋯ menu.
    pub header: bool,
    pub side: ButtonSide,
    pub moves: ButtonMoves,
}

fn id_of(entry: &Value) -> Option<&str> {
    entry.get("id").and_then(Value::as_str)
}

fn is_off(entry: &Value) -> bool {
    entry.get("off").and_then(Value::as_bool).unwrap_or(false)
}

/// `buttons` as `layout` orders them, the off ones kept in their place. A layout that turns none of them on gives
/// no order, as config resolution reads it.
fn ordered<'a>(buttons: &'a [ConfigButton], layout: &[Value]) -> Vec<&'a ConfigButton> {
    let mut found: Vec<&ConfigButton> = buttons.iter().collect();
    let places = layout.iter().any(|entry| {
        !is_off(entry)
            && buttons
                .iter()
                .any(|button| id_of(entry) == Some(button.id.as_str()))
    });
    if !places {
        return found;
    }
    found.sort_by_key(|button| {
        layout
            .iter()
            .position(|entry| id_of(entry) == Some(button.id.as_str()))
            .unwrap_or(layout.len())
    });

    found
}

fn turned_off(layout: &[Value], id: &str) -> bool {
    layout
        .iter()
        .any(|entry| id_of(entry) == Some(id) && is_off(entry))
}

const fn detail(button: &ConfigButton) -> &'static str {
    use ob_proto::gui::ConfigButtonKind::{Run, Status, Unknown, Url};

    match (button.kind, button.status) {
        (Url, true) => "Opens a link. Shows in the header once its status prints.",
        (Url, false) => "Opens a link. Shows in the ⋯ menu.",
        (Run, true) => "Runs a command. Shows in the header once its status prints.",
        (Run, false) => "Runs a command. Shows in the ⋯ menu.",
        (Status | Unknown, _) => "Shows a status in the header once it prints.",
    }
}

pub(crate) fn items(buttons: &[ConfigButton], layout: &[Value]) -> Vec<ButtonItem> {
    let ordered = ordered(buttons, layout);

    ordered
        .iter()
        .enumerate()
        .map(|(at, button)| {
            let same_side = |other: &&&ConfigButton| other.left == button.left;

            ButtonItem {
                id: button.id.clone(),
                label: plain(&button.label),
                detail: detail(button),
                on: !turned_off(layout, &button.id),
                header: button.status,
                side: if button.left {
                    ButtonSide::Left
                } else {
                    ButtonSide::Right
                },
                moves: ButtonMoves {
                    left: ordered.iter().take(at).any(|other| same_side(&other)),
                    right: ordered
                        .iter()
                        .skip(at.saturating_add(1))
                        .any(|other| same_side(&other)),
                },
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Change {
    Toggle,
    Left,
    Right,
}

/// The layout that draws `order` with `off` turned off: only the off ones while the order is the configured one, so
/// another repo's own buttons keep their places. Entries naming another scope's buttons are kept.
fn written(
    buttons: &[ConfigButton],
    order: &[&ConfigButton],
    layout: &[Value],
    off: impl Fn(&str) -> bool,
) -> Vec<Value> {
    let moved = order
        .iter()
        .zip(buttons)
        .any(|(held, configured)| held.id != configured.id);
    let others = layout
        .iter()
        .filter(|entry| id_of(entry).is_none_or(|id| buttons.iter().all(|button| button.id != id)));

    order
        .iter()
        .filter_map(|button| {
            if off(&button.id) {
                Some(json!({ "id": button.id, "off": true }))
            } else {
                moved.then(|| json!({ "id": button.id }))
            }
        })
        .chain(others.cloned())
        .collect()
}

/// The layout to save after `change` to `id`, none when it draws what `inherited` already does. A move swaps with the
/// next button on the same side, so it always shows.
pub(crate) fn changed(
    buttons: &[ConfigButton],
    layout: &[Value],
    inherited: &[Value],
    id: &str,
    change: Change,
) -> Option<Vec<Value>> {
    let mut order = ordered(buttons, layout);

    if let Some(at) = order.iter().position(|button| button.id == id) {
        let left = order.get(at).is_some_and(|button| button.left);
        let same = |other: &usize| order.get(*other).is_some_and(|button| button.left == left);
        let with = match change {
            Change::Toggle => None,
            Change::Left => (0..at).rev().find(same),
            Change::Right => (at.saturating_add(1)..order.len()).find(same),
        };

        if let Some(with) = with {
            order.swap(at, with);
        }
    }

    let next = written(buttons, &order, layout, |button| {
        turned_off(layout, button) != (matches!(change, Change::Toggle) && button == id)
    });
    let kept = written(buttons, &ordered(buttons, inherited), inherited, |button| {
        turned_off(inherited, button)
    });

    (next != kept).then_some(next)
}

#[cfg(test)]
mod tests {
    use ob_proto::gui::ConfigButtonKind;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    fn button(id: &str, left: bool) -> ConfigButton {
        ConfigButton {
            id: id.to_owned(),
            label: id.to_owned(),
            kind: ConfigButtonKind::Run,
            status: true,
            left,
        }
    }

    fn three() -> Vec<ConfigButton> {
        vec![button("a", false), button("b", true), button("c", false)]
    }

    #[rstest]
    #[case::past_the_other_side("c", Change::Left, Some(json!([{"id":"c"},{"id":"b"},{"id":"a"}])))]
    #[case::off_says_only_that("a", Change::Toggle, Some(json!([{"id":"a","off":true}])))]
    #[case::no_neighbour("b", Change::Right, None)]
    fn an_edit_writes_what_it_changes(
        #[case] id: &str,
        #[case] change: Change,
        #[case] want: Option<Value>,
    ) {
        let next = changed(&three(), &[], &[], id, change);

        assert_eq!(next.map(Value::from), want);
    }

    #[rstest]
    #[case::back_on(json!([{"id":"a","off":true}]), json!([]), "a", Change::Toggle)]
    #[case::moved_back(json!([{"id":"c"},{"id":"b"},{"id":"a"}]), json!([]), "c", Change::Right)]
    #[case::back_to_the_inherited(
        json!([{"id":"a","off":true},{"id":"b","off":true}]),
        json!([{"id":"a","off":true}]),
        "b",
        Change::Toggle
    )]
    fn undoing_an_edit_saves_nothing(
        #[case] layout: Value,
        #[case] inherited: Value,
        #[case] id: &str,
        #[case] change: Change,
    ) {
        let entries = |value: Value| value.as_array().cloned().unwrap_or_default();

        let next = changed(&three(), &entries(layout), &entries(inherited), id, change);

        assert_eq!(next, None);
    }

    #[test]
    fn an_entry_for_another_repos_button_is_kept() {
        let layout = [json!({"id": "elsewhere", "off": true})];

        let next = changed(&three(), &layout, &[], "a", Change::Toggle);

        assert_eq!(
            next,
            Some(vec![
                json!({"id": "a", "off": true}),
                json!({"id": "elsewhere", "off": true})
            ])
        );
    }
}
