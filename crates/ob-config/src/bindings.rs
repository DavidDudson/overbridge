//! The keys each pane already uses, so a `bindings` entry never shadows one. The tables copy the panes' own key tables.

use serde_json::Value;

use crate::window_keys::{PRESSABLE, RESERVED};

/// In the order conflicts are listed.
const PANES: [(&str, &str); 4] = [
    ("sidebar", "sidebar"),
    ("tickets", "Work pane"),
    ("prs", "PRs pane"),
    ("gui", "window"),
];

const SIDEBAR_KEYS: &[(&str, &str)] = &[
    ("j", "next tab"),
    ("k", "previous tab"),
    ("h", "tab history back"),
    ("l", "tab history forward"),
    ("q", "quit"),
    ("?", "help"),
    ("a", "next tab needing you"),
    ("p", "the Perf tab"),
    ("A", "the artifacts viewer"),
    ("R", "review proposals"),
    ("f", "focus"),
    ("v", "compact / wide cards"),
    ("z", "freeze"),
    ("d", "kill"),
    ("s", "sort order"),
    ("b", "group by decorator / lanes"),
    ("n", "new workspace"),
    (" ", "expand this card"),
];

const TICKET_KEYS: &[(&str, &str)] = &[
    ("j", "down"),
    ("k", "up"),
    ("g", "top"),
    ("G", "bottom"),
    ("l", "in"),
    ("h", "back"),
    ("/", "filter"),
    ("s", "sort"),
    (">", "sort-next"),
    ("]", "sort-next"),
    ("<", "sort-prev"),
    ("[", "sort-prev"),
    ("S", "sort-dir"),
    ("v", "view"),
    ("n", "new"),
    ("o", "open"),
    ("x", "silence"),
    ("z", "freeze"),
    ("r", "refresh"),
    ("q", "quit"),
];

/// Later rows win, as in the table a pane builds from the shared keys, its actions and its watch keys.
const PR_KEYS: &[(&str, &str)] = &[
    ("j", "down"),
    ("k", "up"),
    ("g", "top"),
    ("G", "bottom"),
    ("s", "sort"),
    ("v", "view"),
    ("o", "open"),
    ("x", "silence"),
    ("r", "refresh"),
    (" ", "expand"),
    ("q", "quit"),
    ("P", "post"),
    ("A", "approve"),
    ("X", "dismiss"),
    ("m", "merge"),
    ("y", "ready"),
    ("u", "update branch"),
    ("R", "rerun failed"),
    ("A", "auto-merge"),
    ("A", "stop auto-merge"),
    ("w", "pause / resume watch"),
    ("W", "wake workspace"),
];

/// None when a binding may take `key`; digits and the pane's own keys are taken.
#[must_use]
pub fn key_owner(pane: &str, key: &str) -> Option<&'static str> {
    if pane == "gui" {
        return PRESSABLE
            .iter()
            .chain(RESERVED)
            .find(|(owned, _)| *owned == key)
            .map(|(_, what)| *what);
    }
    if key.len() == 1 && key.bytes().all(|byte| byte.is_ascii_digit()) {
        return Some("a number key");
    }

    let table = match pane {
        "sidebar" => SIDEBAR_KEYS,
        "tickets" => TICKET_KEYS,
        _ => PR_KEYS,
    };

    table
        .iter()
        .rev()
        .find(|(owned, _)| *owned == key)
        .map(|(_, what)| *what)
}

/// JavaScript's order: whole-number keys first, ascending, then the rest as written.
fn js_key_order(keys: impl Iterator<Item = String>) -> Vec<String> {
    let (mut numbers, others): (Vec<String>, Vec<String>) = keys.partition(|key| {
        !key.is_empty()
            && key.bytes().all(|byte| byte.is_ascii_digit())
            && (key == "0" || !key.starts_with('0'))
    });

    numbers.sort_by_key(|key| key.parse::<u64>().unwrap_or(u64::MAX));
    numbers.extend(others);

    numbers
}

/// One line per clash: `bindings.prs.m: 'm' is taken by merge in the Pull Requests pane`.
#[must_use]
pub fn binding_conflicts(bindings: Option<&Value>) -> Vec<String> {
    let mut out = Vec::new();

    for (pane, title) in PANES {
        let keys = bindings
            .and_then(|all| all.get(pane))
            .and_then(Value::as_object)
            .map_or_else(Vec::new, |map| js_key_order(map.keys().cloned()));

        for key in keys {
            if let Some(owner) = key_owner(pane, &key) {
                out.push(format!(
                    "bindings.{pane}.{key}: '{key}' is taken by {owner} in the {title}"
                ));
            }
        }
    }

    out
}

/// Clashes in `after` but not `before`: what an edit of the root config adds.
#[must_use]
pub fn new_conflicts(before: Option<&Value>, after: Option<&Value>) -> Vec<String> {
    let had = binding_conflicts(before);

    binding_conflicts(after)
        .into_iter()
        .filter(|line| !had.contains(line))
        .collect()
}
