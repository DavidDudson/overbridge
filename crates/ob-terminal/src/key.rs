//! Keys to the bytes a program reads: xterm's legacy encoding, and the kitty keyboard protocol when it is on.

use crate::modes::{InputModes, KittyFlags};

/// Shift, alt, control and super held with a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Modifiers(u8);

impl Modifiers {
    /// Nothing held.
    pub const NONE: Self = Self(0);
    /// Shift.
    pub const SHIFT: Self = Self(1);
    /// Alt, or option.
    pub const ALT: Self = Self(2);
    /// Control.
    pub const CONTROL: Self = Self(4);
    /// Super, command or the logo key.
    pub const SUPER: Self = Self(8);

    /// Both sets together.
    #[must_use]
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether every modifier of `other` is held.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any modifier of `other` is held.
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// Whether nothing is held.
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.0 == 0
    }

    /// The number xterm and kitty write: one plus the bits.
    const fn parameter(self) -> u8 {
        self.0.saturating_add(1)
    }
}

/// A key as the toolkit reports it, before any text it produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// A key that prints: the character it has with no modifier held.
    Char(char),
    /// Enter or return.
    Enter,
    /// Tab.
    Tab,
    /// Backspace.
    Backspace,
    /// Escape.
    Escape,
    /// Arrow up.
    Up,
    /// Arrow down.
    Down,
    /// Arrow left.
    Left,
    /// Arrow right.
    Right,
    /// Home.
    Home,
    /// End.
    End,
    /// Page up.
    PageUp,
    /// Page down.
    PageDown,
    /// Insert.
    Insert,
    /// Delete.
    Delete,
    /// F1 to F12.
    Function(u8),
}

/// Whether a key went down, repeated or came up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    /// Went down.
    Press,
    /// Held long enough to repeat.
    Repeat,
    /// Came up.
    Release,
}

impl KeyKind {
    const fn code(self) -> u8 {
        match self {
            Self::Press => 1,
            Self::Repeat => 2,
            Self::Release => 3,
        }
    }
}

/// One key event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyEvent {
    /// The key.
    pub key: Key,
    /// What was held.
    pub modifiers: Modifiers,
    /// The text the toolkit produced for it (shift, dead keys and the input method applied), if any.
    pub text: Option<String>,
    /// Down, repeat or up.
    pub kind: KeyKind,
}

impl KeyEvent {
    /// A press with no modifier and no text.
    #[must_use]
    pub const fn press(key: Key) -> Self {
        Self {
            key,
            modifiers: Modifiers::NONE,
            text: None,
            kind: KeyKind::Press,
        }
    }

    /// A press of a printing key with the text it produced.
    #[must_use]
    pub fn typed(key: char, text: &str) -> Self {
        Self {
            key: Key::Char(key),
            modifiers: Modifiers::NONE,
            text: Some(text.to_owned()),
            kind: KeyKind::Press,
        }
    }

    /// The same event with modifiers held.
    #[must_use]
    pub const fn with(mut self, modifiers: Modifiers) -> Self {
        self.modifiers = modifiers;
        self
    }

    /// The same event with another kind.
    #[must_use]
    pub const fn of_kind(mut self, kind: KeyKind) -> Self {
        self.kind = kind;
        self
    }
}

const ESC: u8 = 0x1b;

/// The bytes to write to the program for a key event; empty when the event sends nothing (a release in legacy
/// mode, or a key with no encoding).
#[must_use]
pub fn encode_key(event: &KeyEvent, modes: InputModes) -> Vec<u8> {
    if modes.kitty.any()
        && let Some(bytes) = kitty_key(event, modes.kitty)
    {
        return bytes;
    }
    if event.kind == KeyKind::Release {
        return Vec::new();
    }
    legacy_key(event, modes)
}

fn legacy_key(event: &KeyEvent, modes: InputModes) -> Vec<u8> {
    let held = event.modifiers;
    let bytes = match event.key {
        Key::Char(ch) => legacy_char(ch, event),
        Key::Enter => vec![b'\r'],
        Key::Tab if held.contains(Modifiers::SHIFT) => b"\x1b[Z".to_vec(),
        Key::Tab => vec![b'\t'],
        Key::Backspace if held.contains(Modifiers::CONTROL) => vec![0x08],
        Key::Backspace => vec![0x7f],
        Key::Escape => vec![ESC],
        Key::Up => cursor_key(b'A', held, modes),
        Key::Down => cursor_key(b'B', held, modes),
        Key::Right => cursor_key(b'C', held, modes),
        Key::Left => cursor_key(b'D', held, modes),
        Key::Home => cursor_key(b'H', held, modes),
        Key::End => cursor_key(b'F', held, modes),
        Key::Insert => tilde_key(2, held),
        Key::Delete => tilde_key(3, held),
        Key::PageUp => tilde_key(5, held),
        Key::PageDown => tilde_key(6, held),
        Key::Function(number) => function_key(number, held),
    };
    let prefixed = matches!(
        event.key,
        Key::Char(_) | Key::Enter | Key::Tab | Key::Backspace | Key::Escape
    );
    if prefixed && held.contains(Modifiers::ALT) && !bytes.is_empty() {
        let mut out = vec![ESC];
        out.extend(bytes);
        return out;
    }
    bytes
}

fn legacy_char(ch: char, event: &KeyEvent) -> Vec<u8> {
    if event.modifiers.contains(Modifiers::CONTROL)
        && let Some(byte) = control_byte(ch)
    {
        return vec![byte];
    }
    event
        .text
        .as_deref()
        .map_or_else(|| ch.to_string(), str::to_owned)
        .into_bytes()
}

fn control_byte(ch: char) -> Option<u8> {
    match ch {
        ' ' | '@' | '2' => Some(0),
        '[' | '3' => Some(0x1b),
        '\\' | '4' => Some(0x1c),
        ']' | '5' => Some(0x1d),
        '^' | '6' => Some(0x1e),
        '_' | '7' => Some(0x1f),
        '?' => Some(0x7f),
        letter if letter.is_ascii_alphabetic() => u8::try_from(letter.to_ascii_lowercase())
            .ok()
            .map(|byte| byte & 0x1f),
        _ => None,
    }
}

fn cursor_key(letter: u8, held: Modifiers, modes: InputModes) -> Vec<u8> {
    if !held.is_none() {
        return format!("\x1b[1;{}{}", held.parameter(), char::from(letter)).into_bytes();
    }
    let introducer = if modes.application_cursor { b'O' } else { b'[' };
    vec![ESC, introducer, letter]
}

fn tilde_key(code: u8, held: Modifiers) -> Vec<u8> {
    if held.is_none() {
        format!("\x1b[{code}~").into_bytes()
    } else {
        format!("\x1b[{code};{}~", held.parameter()).into_bytes()
    }
}

/// The first number and the last character of a function key's CSI form: F1 to F4 are `1 P` to `1 S`, the rest `n ~`.
const fn function_code(number: u8) -> Option<(u8, char)> {
    match number {
        1 => Some((1, 'P')),
        2 => Some((1, 'Q')),
        3 => Some((1, 'R')),
        4 => Some((1, 'S')),
        5 => Some((15, '~')),
        6 => Some((17, '~')),
        7 => Some((18, '~')),
        8 => Some((19, '~')),
        9 => Some((20, '~')),
        10 => Some((21, '~')),
        11 => Some((23, '~')),
        12 => Some((24, '~')),
        _ => None,
    }
}

fn function_key(number: u8, held: Modifiers) -> Vec<u8> {
    match function_code(number) {
        Some((_, letter)) if held.is_none() && letter != '~' => {
            format!("\x1bO{letter}").into_bytes()
        }
        Some((code, '~')) => tilde_key(code, held),
        Some((code, letter)) => format!("\x1b[{code};{}{letter}", held.parameter()).into_bytes(),
        None => Vec::new(),
    }
}

fn kitty_key(event: &KeyEvent, flags: KittyFlags) -> Option<Vec<u8>> {
    let all = flags.contains(KittyFlags::ALL_KEYS);
    let held = event.modifiers;
    let release = event.kind == KeyKind::Release;
    let reported = flags.contains(KittyFlags::EVENT_TYPES);
    let disambiguate = flags.contains(KittyFlags::DISAMBIGUATE);
    if release && !reported {
        return Some(Vec::new());
    }
    match event.key {
        Key::Char(ch) => {
            let escaped = all
                || (disambiguate
                    && held.intersects(
                        Modifiers::CONTROL
                            .with(Modifiers::ALT)
                            .with(Modifiers::SUPER),
                    ));
            if !escaped {
                return release.then(Vec::new);
            }
            let text = if all && flags.contains(KittyFlags::ASSOCIATED_TEXT) && !release {
                event
                    .text
                    .as_deref()
                    .filter(|text| reportable_text(text, held))
            } else {
                None
            };
            Some(kitty_u(
                u32::from(ch.to_lowercase().next().unwrap_or(ch)),
                event,
                reported,
                text,
            ))
        }
        Key::Enter | Key::Tab | Key::Backspace => {
            let code = match event.key {
                Key::Enter => 13,
                Key::Tab => 9,
                Key::Backspace => 127,
                Key::Char(_)
                | Key::Escape
                | Key::Up
                | Key::Down
                | Key::Left
                | Key::Right
                | Key::Home
                | Key::End
                | Key::PageUp
                | Key::PageDown
                | Key::Insert
                | Key::Delete
                | Key::Function(_) => return None,
            };
            if all || (!held.is_none() && disambiguate) {
                Some(kitty_u(code, event, reported, None))
            } else {
                release.then(Vec::new)
            }
        }
        Key::Escape if all || disambiguate => Some(kitty_u(27, event, reported, None)),
        Key::Escape => release.then(Vec::new),
        Key::Up
        | Key::Down
        | Key::Left
        | Key::Right
        | Key::Home
        | Key::End
        | Key::PageUp
        | Key::PageDown
        | Key::Insert
        | Key::Delete
        | Key::Function(_) => kitty_functional(event, reported),
    }
}

/// Text kitty may report with a key: printable, and not the product of a control or alt chord.
fn reportable_text(text: &str, held: Modifiers) -> bool {
    !text.is_empty()
        && !text.chars().any(char::is_control)
        && !held.intersects(
            Modifiers::CONTROL
                .with(Modifiers::ALT)
                .with(Modifiers::SUPER),
        )
}

/// `modifiers[:event]` as kitty writes it.
fn modifier_field(held: Modifiers, kind: Option<u8>) -> String {
    kind.map_or_else(
        || held.parameter().to_string(),
        |code| format!("{}:{code}", held.parameter()),
    )
}

fn reported_kind(event: &KeyEvent, reported: bool) -> Option<u8> {
    (reported && event.kind != KeyKind::Press).then(|| event.kind.code())
}

fn kitty_u(code: u32, event: &KeyEvent, reported: bool, text: Option<&str>) -> Vec<u8> {
    let kind = reported_kind(event, reported);
    let mut fields = vec![code.to_string()];
    if !event.modifiers.is_none() || kind.is_some() || text.is_some() {
        fields.push(modifier_field(event.modifiers, kind));
    }
    if let Some(text) = text {
        let points: Vec<String> = text.chars().map(|ch| u32::from(ch).to_string()).collect();
        fields.push(points.join(":"));
    }
    format!("\x1b[{}u", fields.join(";")).into_bytes()
}

/// Arrows, editing keys and function keys keep their legacy form unless a modifier or an event type must be said.
fn kitty_functional(event: &KeyEvent, reported: bool) -> Option<Vec<u8>> {
    let kind = reported_kind(event, reported);
    if event.modifiers.is_none() && kind.is_none() {
        return None;
    }
    let (code, last) = match event.key {
        Key::Up => (1, 'A'),
        Key::Down => (1, 'B'),
        Key::Right => (1, 'C'),
        Key::Left => (1, 'D'),
        Key::Home => (1, 'H'),
        Key::End => (1, 'F'),
        Key::Insert => (2, '~'),
        Key::Delete => (3, '~'),
        Key::PageUp => (5, '~'),
        Key::PageDown => (6, '~'),
        Key::Function(number) => function_code(number)?,
        Key::Char(_) | Key::Enter | Key::Tab | Key::Backspace | Key::Escape => return None,
    };
    Some(
        format!(
            "\x1b[{code};{}{last}",
            modifier_field(event.modifiers, kind)
        )
        .into_bytes(),
    )
}
