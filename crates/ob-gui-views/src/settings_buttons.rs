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

/// `buttons` as `layout` orders them, the off ones kept in their place.
fn ordered<'a>(buttons: &'a [ConfigButton], layout: &[Value]) -> Vec<&'a ConfigButton> {
    let mut found: Vec<&ConfigButton> = buttons.iter().collect();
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

/// The layout after `change` to `id`, and whether it says no more than the configured list does. A move swaps with
/// the next button on the same side, so it always shows. Entries naming another scope's buttons are kept.
pub(crate) fn changed(
    buttons: &[ConfigButton],
    layout: &[Value],
    id: &str,
    change: Change,
) -> (Vec<Value>, bool) {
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

    let off = |button: &str| {
        turned_off(layout, button) != (matches!(change, Change::Toggle) && button == id)
    };
    let others: Vec<&Value> = layout
        .iter()
        .filter(|entry| id_of(entry).is_none_or(|id| buttons.iter().all(|button| button.id != id)))
        .collect();
    let natural = others.is_empty()
        && order.iter().zip(buttons).all(|(held, configured)| held.id == configured.id)
        && buttons.iter().all(|button| !off(&button.id));
    let next = order
        .iter()
        .map(|button| {
            if off(&button.id) {
                json!({ "id": button.id, "off": true })
            } else {
                json!({ "id": button.id })
            }
        })
        .chain(others.into_iter().cloned())
        .collect();

    (next, natural)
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
    #[case::past_the_other_side("c", Change::Left, json!([{"id":"c"},{"id":"b"},{"id":"a"}]))]
    #[case::off("a", Change::Toggle, json!([{"id":"a","off":true},{"id":"b"},{"id":"c"}]))]
    #[case::no_neighbour("b", Change::Right, json!([{"id":"a"},{"id":"b"},{"id":"c"}]))]
    fn an_edit_writes_every_id_in_order(
        #[case] id: &str,
        #[case] change: Change,
        #[case] want: Value,
    ) {
        let (next, _) = changed(&three(), &[], id, change);

        assert_eq!(Value::from(next), want);
    }

    #[test]
    fn turning_a_button_back_on_says_nothing_again() {
        let off = [json!({"id": "a", "off": true})];

        let (_, natural) = changed(&three(), &off, "a", Change::Toggle);

        assert!(natural);
    }

    #[test]
    fn an_entry_for_another_repos_button_is_kept() {
        let layout = [json!({"id": "elsewhere", "off": true})];

        let (next, natural) = changed(&three(), &layout, "a", Change::Toggle);

        assert_eq!(next.last(), Some(&json!({"id": "elsewhere", "off": true})));
        assert!(!natural);
    }
}
