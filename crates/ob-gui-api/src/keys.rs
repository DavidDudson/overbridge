//! The key table every list pane shares: a key means the same action in every pane. It is the one table.

use crate::pane::{Key, Modifiers};
use crate::workspaces::Step;

/// What a key does, in every pane that supports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Down,
    Up,
    Top,
    Bottom,
    Enter,
    In,
    Back,
    Filter,
    Sort,
    SortNext,
    SortPrev,
    SortDir,
    NextTable,
    PrevTable,
    View,
    Source,
    New,
    Open,
    Silence,
    Delete,
    Freeze,
    Refresh,
    Expand,
    Fold,
    Group,
    Quit,
    Post,
    Approve,
    Dismiss,
    Edit,
    Restart,
    Item,
}

/// Every binding, in table order; the first key of an action is the one a legend shows.
const KEYS: [(Action, &[&str]); 32] = [
    (Action::Down, &["j", "down"]),
    (Action::Up, &["k", "up"]),
    (Action::Top, &["g"]),
    (Action::Bottom, &["G"]),
    (Action::Enter, &["enter"]),
    (Action::In, &["l", "right"]),
    (Action::Back, &["escape", "h", "left"]),
    (Action::Filter, &["/"]),
    (Action::Sort, &["s"]),
    (Action::SortNext, &[">", "]"]),
    (Action::SortPrev, &["<", "["]),
    (Action::SortDir, &["S"]),
    (Action::NextTable, &["tab"]),
    (Action::PrevTable, &["shift-tab"]),
    (Action::View, &["v"]),
    (Action::Source, &["f"]),
    (Action::New, &["n"]),
    (Action::Open, &["o"]),
    (Action::Silence, &["x"]),
    (Action::Delete, &["d"]),
    (Action::Freeze, &["z"]),
    (Action::Refresh, &["r"]),
    (Action::Expand, &[" "]),
    (Action::Fold, &["c"]),
    (Action::Group, &["b"]),
    (Action::Quit, &["q", "ctrl-c"]),
    (Action::Post, &["P"]),
    (Action::Approve, &["A"]),
    (Action::Dismiss, &["X"]),
    (Action::Edit, &["e"]),
    (Action::Restart, &["R"]),
    (Action::Item, &["i"]),
];

/// What the workspace list supports, in legend order.
pub const WORKSPACE_LIST: [Action; 20] = [
    Action::Down,
    Action::Up,
    Action::Top,
    Action::Bottom,
    Action::Enter,
    Action::Item,
    Action::New,
    Action::Edit,
    Action::Open,
    Action::Restart,
    Action::Delete,
    Action::Dismiss,
    Action::Freeze,
    Action::Expand,
    Action::Fold,
    Action::Sort,
    Action::Source,
    Action::View,
    Action::Group,
    Action::Quit,
];

impl Action {
    /// The key a legend shows for this action.
    #[must_use]
    pub fn key(self) -> &'static str {
        KEYS.iter()
            .find(|(action, _)| *action == self)
            .and_then(|(_, keys)| keys.first())
            .copied()
            .unwrap_or_default()
    }

    /// The selection move this action means, for the movement actions.
    #[must_use]
    pub const fn step(self) -> Option<Step> {
        match self {
            Self::Down => Some(Step::Next),
            Self::Up => Some(Step::Previous),
            Self::Top => Some(Step::First),
            Self::Bottom => Some(Step::Last),
            Self::Enter
            | Self::In
            | Self::Back
            | Self::Filter
            | Self::Sort
            | Self::SortNext
            | Self::SortPrev
            | Self::SortDir
            | Self::NextTable
            | Self::PrevTable
            | Self::View
            | Self::Source
            | Self::New
            | Self::Open
            | Self::Silence
            | Self::Delete
            | Self::Freeze
            | Self::Refresh
            | Self::Expand
            | Self::Fold
            | Self::Group
            | Self::Quit
            | Self::Post
            | Self::Approve
            | Self::Dismiss
            | Self::Edit
            | Self::Restart
            | Self::Item => None,
        }
    }
}

/// The action a key means everywhere.
#[must_use]
pub fn action_of(key: &str) -> Option<Action> {
    KEYS.iter()
        .find(|(_, keys)| keys.contains(&key))
        .map(|(action, _)| *action)
}

/// `key`'s action when the pane's `keyset` supports it; a key a pane lacks falls through.
#[must_use]
pub fn resolve(keyset: &[Action], key: &str) -> Option<Action> {
    action_of(key).filter(|action| keyset.contains(action))
}

/// The table's name for a key press: the key's own name (`down`, `enter`, `escape`, `tab`), `" "` for space, an
/// upper-case letter with shift, `shift-tab`, and `ctrl-<key>` with control.
#[must_use]
pub fn key_name(key: &Key) -> String {
    let base = if key.name == "space" { " " } else { &key.name };
    if key.modifiers.contains(Modifiers::CTRL) {
        return format!("ctrl-{base}");
    }
    let shift = key.modifiers.contains(Modifiers::SHIFT);
    if shift && base == "tab" {
        return "shift-tab".to_owned();
    }
    if shift && base.chars().count() == 1 {
        return base.to_uppercase();
    }
    base.to_owned()
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::{Action, KEYS, WORKSPACE_LIST, action_of, key_name, resolve};
    use crate::pane::{Key, Modifiers};
    use crate::workspaces::Step;

    #[test]
    fn no_key_means_two_actions() {
        let mut seen: Vec<&str> = KEYS
            .iter()
            .flat_map(|(_, keys)| keys.iter().copied())
            .collect();
        let total = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), total);
    }

    #[test]
    fn a_pane_resolves_only_the_actions_it_supports() {
        let cases = [
            ("j", Some(Action::Down)),
            ("down", Some(Action::Down)),
            ("G", Some(Action::Bottom)),
            ("enter", Some(Action::Enter)),
            ("ctrl-c", Some(Action::Quit)),
            ("d", Some(Action::Delete)),
            ("z", Some(Action::Freeze)),
            ("n", Some(Action::New)),
            (" ", Some(Action::Expand)),
            ("c", Some(Action::Fold)),
            ("s", Some(Action::Sort)),
            ("f", Some(Action::Source)),
            ("v", Some(Action::View)),
            ("b", Some(Action::Group)),
            ("o", Some(Action::Open)),
            ("R", Some(Action::Restart)),
            ("i", Some(Action::Item)),
            ("zz", None),
        ];
        for (key, expect) in cases {
            assert_eq!(resolve(&WORKSPACE_LIST, key), expect, "{key}");
        }
        assert_eq!(action_of("v"), Some(Action::View));
    }

    #[test]
    fn key_presses_take_the_tables_names() {
        let cases = [
            ("down", Modifiers::NONE, "down"),
            ("space", Modifiers::NONE, " "),
            ("g", Modifiers::SHIFT, "G"),
            ("tab", Modifiers::SHIFT, "shift-tab"),
            ("c", Modifiers::CTRL, "ctrl-c"),
            ("enter", Modifiers::SHIFT, "enter"),
        ];
        for (name, modifiers, expect) in cases {
            let key = Key {
                name: name.to_owned(),
                modifiers,
            };
            assert_eq!(key_name(&key), expect, "{name}");
        }
    }

    #[test]
    fn movement_actions_map_to_selection_steps() {
        assert_eq!(Action::Down.step(), Some(Step::Next));
        assert_eq!(Action::Bottom.step(), Some(Step::Last));
        assert_eq!(Action::Quit.step(), None);
        assert_eq!(Action::Enter.key(), "enter");
        assert_eq!(Action::Back.key(), "escape");
    }
}
