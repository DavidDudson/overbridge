//! The chords the desktop window takes itself, which a `bindings.gui` entry never shadows.

/// Chords a `press` may name, with what they do.
pub(crate) const PRESSABLE: &[(&str, &str)] = &[
    ("alt-space", "Go to where you are needed"),
    ("alt-w", "Next waiting workspace"),
    ("alt-]", "Next tab"),
    ("alt-[", "Previous tab"),
    ("alt-.", "Next workspace"),
    ("alt-,", "Previous workspace"),
    ("alt-1", "Workspace 1"),
    ("alt-2", "Workspace 2"),
    ("alt-3", "Workspace 3"),
    ("alt-4", "Workspace 4"),
    ("alt-5", "Workspace 5"),
    ("alt-6", "Workspace 6"),
    ("alt-7", "Workspace 7"),
    ("alt-8", "Workspace 8"),
    ("alt-9", "Workspace 9"),
    ("alt-x", "Close tab"),
    ("alt-t", "Top pane"),
    ("alt-n", "Turns drawer"),
    ("alt-escape", "Back to the list"),
    ("alt-s", "Agent or shell"),
    ("alt-d", "Diff"),
    ("alt-shift-d", "Full diff"),
    ("alt-a", "Agent side"),
    ("alt-z", "Maximize or restore a side"),
    ("alt-e", "Editor"),
    ("ctrl-alt-c", "Resume in the shell"),
    ("alt-i", "Chat composer"),
    ("alt-l", "Local review"),
    ("alt-p", "Proposals"),
    ("alt-r", "Requests"),
    ("alt-m", "Perf"),
    ("alt-o", "Artifacts"),
    ("alt-k", "Tasks"),
    ("alt-u", "Inbox"),
    ("ctrl-,", "Settings"),
];

/// Taken by the window or its terminal, but not something a `press` names.
pub(crate) const RESERVED: &[(&str, &str)] = &[
    ("ctrl-space", "the leader chord"),
    ("ctrl-k", "the command palette"),
    ("ctrl-shift-c", "Copy"),
    ("ctrl-shift-v", "Paste"),
];

const MODIFIERS: [&str; 4] = ["ctrl-", "alt-", "shift-", "super-"];

const NAMED: [&str; 24] = [
    "space",
    "enter",
    "tab",
    "escape",
    "backspace",
    "delete",
    "insert",
    "up",
    "down",
    "left",
    "right",
    "home",
    "end",
    "pageup",
    "pagedown",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
];

/// A chord as the window names a press: modifiers in the order ctrl, alt, shift, super, at least one of ctrl, alt
/// or super, then a lower-case key.
#[must_use]
pub fn is_window_chord(chord: &str) -> bool {
    let mut held = [false; MODIFIERS.len()];
    let key = MODIFIERS
        .iter()
        .zip(&mut held)
        .fold(chord, |rest, (modifier, held)| {
            rest.strip_prefix(modifier).map_or(rest, |after| {
                *held = true;
                after
            })
        });
    let [ctrl, alt, shift, logo] = held;
    let single = matches!(
        key.as_bytes(),
        [only] if only.is_ascii_graphic() && !only.is_ascii_uppercase()
    );

    // The window names a shifted digit or symbol by the symbol it types, so shift never arrives with one.
    let shifted_symbol = shift && single && !key.bytes().all(|byte| byte.is_ascii_lowercase());

    (ctrl || alt || logo)
        && !shifted_symbol
        && (single || NAMED.contains(&key) || matches!(key, "f10" | "f11" | "f12"))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Os {
    Mac,
    Other,
}

/// What the window does with `chord`, counting the chords it takes with more modifiers held.
pub(crate) fn window_owner(chord: &str) -> Option<&'static str> {
    let os = if cfg!(target_os = "macos") {
        Os::Mac
    } else {
        Os::Other
    };
    owner_under(chord, ob_channel::next_major(), os)
}

/// Alt-K, Alt-U and Ctrl-, became the window's after configs could bind them, so only the next major takes them back.
fn owner_under(chord: &str, next_major: bool, os: Os) -> Option<&'static str> {
    // Cmd-K opens search on macOS, but a config could bind it before that.
    if chord == "super-k" {
        return (os == Os::Mac && next_major).then_some("the command palette");
    }

    if matches!(chord, "alt-k" | "alt-u" | "ctrl-,") && !next_major {
        return None;
    }
    let owned = |name: &str| {
        PRESSABLE
            .iter()
            .chain(RESERVED)
            .find(|(owned, _)| *owned == name)
            .map(|(_, what)| *what)
    };

    owned(chord).or_else(|| {
        let key = MODIFIERS.iter().fold(chord, |rest, modifier| {
            rest.strip_prefix(modifier).unwrap_or(rest)
        });
        if !chord.contains("alt-") {
            return None;
        }
        match key {
            "escape" | "t" | "s" | "e" | "i" | "l" | "p" | "r" => owned(&format!("alt-{key}")),
            "c" if chord.starts_with("ctrl-") => owned("ctrl-alt-c"),
            "d" if chord.contains("shift-") => owned("alt-shift-d"),
            "d" => owned("alt-d"),
            _ => None,
        }
    })
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::{Os, PRESSABLE, is_window_chord, owner_under};
    use crate::binding_conflicts;

    #[test]
    fn a_window_chord_holds_ctrl_alt_or_super_in_that_order() {
        let cases = [
            ("alt-g", true),
            ("ctrl-alt-shift-super-g", true),
            ("super-f12", true),
            ("alt--", true),
            ("g", false),
            ("shift-g", false),
            ("f5", false),
            ("alt-", false),
            ("alt-G", false),
            ("alt-ctrl-g", false),
            ("alt-gg", false),
            ("alt-shift-1", false),
            ("ctrl-shift-/", false),
            ("alt-shift-enter", true),
        ];
        for (chord, expect) in cases {
            assert_eq!(is_window_chord(chord), expect, "{chord}");
        }
    }

    #[test]
    fn a_chord_the_window_takes_is_a_clash() {
        let bound = json!({"gui": {"alt-w": {}, "ctrl-shift-c": {}, "alt-g": {}, "ctrl-k": {}, "ctrl-alt-s": {}}});

        assert_eq!(
            binding_conflicts(Some(&bound)),
            [
                "bindings.gui.alt-w: 'alt-w' is taken by Next waiting workspace in the window",
                "bindings.gui.ctrl-shift-c: 'ctrl-shift-c' is taken by Copy in the window",
                "bindings.gui.ctrl-k: 'ctrl-k' is taken by the command palette in the window",
                "bindings.gui.ctrl-alt-s: 'ctrl-alt-s' is taken by Agent or shell in the window",
            ]
        );
    }

    #[test]
    fn only_the_next_major_takes_a_panel_key_from_a_binding() {
        let owners = ["alt-k", "alt-u", "ctrl-,"]
            .map(|chord| [false, true].map(|next_major| owner_under(chord, next_major, Os::Other)));

        assert_eq!(
            owners,
            [
                [None, Some("Tasks")],
                [None, Some("Inbox")],
                [None, Some("Settings")],
            ]
        );
    }

    #[test]
    fn every_chord_the_gui_lists_is_a_clash() {
        let gui = include_str!("../../ob-gui/src/chords.rs");
        let table = gui
            .split_once("const CHORDS")
            .and_then(|(_, after)| after.split_once("];"))
            .map_or("", |(table, _)| table);

        let listed: Vec<_> = table
            .split("chord(")
            .filter_map(|entry| entry.trim_start().strip_prefix('"')?.split_once('"'))
            .map(|(key, _)| key)
            .collect();
        let free: Vec<_> = listed
            .iter()
            .filter(|key| PRESSABLE.iter().all(|(chord, _)| chord != *key))
            .collect();

        assert_eq!((listed.len(), free), (27, Vec::new()));
    }
    #[test]
    fn cmd_k_is_taken_from_a_config_only_on_macos_from_the_next_major() {
        let taken = [
            (false, Os::Other),
            (false, Os::Mac),
            (true, Os::Other),
            (true, Os::Mac),
        ]
        .map(|(next_major, os)| owner_under("super-k", next_major, os).is_some());

        assert_eq!(taken, [false, false, false, true]);
    }
}
