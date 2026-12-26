use gpui::Keystroke;
use ob_terminal::{Key, KeyEvent, KeyKind, Modifiers};

pub(crate) fn modifiers_of(held: gpui::Modifiers) -> Modifiers {
    [
        (held.shift, Modifiers::SHIFT),
        (held.alt, Modifiers::ALT),
        (held.control, Modifiers::CONTROL),
        (held.platform, Modifiers::SUPER),
    ]
    .into_iter()
    .filter(|(down, _)| *down)
    .fold(Modifiers::NONE, |all, (_, modifier)| all.with(modifier))
}

fn key_of(name: &str) -> Option<Key> {
    let named = match name {
        "enter" => Key::Enter,
        "tab" => Key::Tab,
        "backspace" => Key::Backspace,
        "escape" => Key::Escape,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" => Key::PageUp,
        "pagedown" => Key::PageDown,
        "insert" => Key::Insert,
        "delete" => Key::Delete,
        "space" => Key::Char(' '),
        _ => return function_key(name).or_else(|| single_char(name)),
    };
    Some(named)
}

fn function_key(name: &str) -> Option<Key> {
    let number: u8 = name.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&number).then_some(Key::Function(number))
}

fn single_char(name: &str) -> Option<Key> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(ch), None) => Some(Key::Char(ch)),
        _ => None,
    }
}

/// A chord the terminal keeps for itself instead of encoding it for the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Copy,
    Paste,
}

pub(crate) fn shortcut(keystroke: &Keystroke) -> Option<Shortcut> {
    let held = keystroke.modifiers;
    if !(held.control && held.shift) || held.alt || held.platform {
        return None;
    }
    match keystroke.key.as_str() {
        "c" => Some(Shortcut::Copy),
        "v" => Some(Shortcut::Paste),
        _ => None,
    }
}

/// None for a key with no encoding (a bare modifier). A release carries no text.
#[must_use]
pub fn key_event(keystroke: &Keystroke, kind: KeyKind) -> Option<KeyEvent> {
    let key = key_of(&keystroke.key)?;
    let text = match kind {
        KeyKind::Release => None,
        KeyKind::Press | KeyKind::Repeat => keystroke.key_char.clone(),
    };
    Some(KeyEvent {
        key,
        modifiers: modifiers_of(keystroke.modifiers),
        text,
        kind,
    })
}

#[cfg(test)]
mod tests {
    use gpui::Modifiers as Held;
    use pretty_assertions::assert_eq;

    use super::*;

    fn stroke(name: &str, text: Option<&str>, held: Held) -> Keystroke {
        Keystroke {
            modifiers: held,
            key: name.to_owned(),
            key_char: text.map(str::to_owned),
        }
    }

    fn control() -> Held {
        Held {
            control: true,
            ..Held::default()
        }
    }

    #[test]
    fn only_control_shift_c_and_v_are_shortcuts() {
        let control_shift = Held {
            shift: true,
            ..control()
        };
        let cases = [
            ("c", control_shift, Some(Shortcut::Copy)),
            ("v", control_shift, Some(Shortcut::Paste)),
            ("c", control(), None),
            ("v", control(), None),
            ("x", control_shift, None),
        ];
        for (name, held, expected) in cases {
            assert_eq!(shortcut(&stroke(name, None, held)), expected, "{name}");
        }
    }

    #[test]
    fn keystrokes_become_key_events() {
        let shift_alt = Held {
            shift: true,
            alt: true,
            ..Held::default()
        };
        let cases = [
            (
                stroke("a", Some("a"), Held::default()),
                KeyKind::Press,
                Some(KeyEvent::typed('a', "a")),
            ),
            (
                stroke("enter", None, Held::default()),
                KeyKind::Press,
                Some(KeyEvent::press(Key::Enter)),
            ),
            (
                stroke("c", None, control()),
                KeyKind::Press,
                Some(KeyEvent::press(Key::Char('c')).with(Modifiers::CONTROL)),
            ),
            (
                stroke("pagedown", None, shift_alt),
                KeyKind::Repeat,
                Some(
                    KeyEvent::press(Key::PageDown)
                        .with(Modifiers::SHIFT.with(Modifiers::ALT))
                        .of_kind(KeyKind::Repeat),
                ),
            ),
            (
                stroke("space", Some(" "), Held::default()),
                KeyKind::Press,
                Some(KeyEvent::typed(' ', " ")),
            ),
            (
                stroke("f5", None, Held::default()),
                KeyKind::Press,
                Some(KeyEvent::press(Key::Function(5))),
            ),
            (
                stroke("a", Some("a"), Held::default()),
                KeyKind::Release,
                Some(KeyEvent::press(Key::Char('a')).of_kind(KeyKind::Release)),
            ),
            (stroke("f13", None, Held::default()), KeyKind::Press, None),
            (stroke("shift", None, Held::default()), KeyKind::Press, None),
        ];
        for (keystroke, kind, expected) in cases {
            assert_eq!(key_event(&keystroke, kind), expected, "{}", keystroke.key);
        }
    }
}
