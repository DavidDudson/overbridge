//! Keys, wheel notches and mouse events from a raw terminal with SGR mouse reporting on.

use super::style::ESC;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Input {
    Key(String),
    Wheel(i64),
    Click {
        col: i64,
        row: i64,
    },
    Drag {
        col: i64,
        row: i64,
    },
    Release {
        col: i64,
        row: i64,
    },
    /// The text of one bracketed paste, never read as keys.
    Paste(String),
}

/// Lines one wheel notch scrolls.
const WHEEL_LINES: i64 = 3;

const NAMED: [(&str, &str); 17] = [
    ("\u{1b}[A", "up"),
    ("\u{1b}OA", "up"),
    ("\u{1b}[B", "down"),
    ("\u{1b}OB", "down"),
    ("\u{1b}[5~", "pgup"),
    ("\u{1b}[6~", "pgdn"),
    ("\u{1b}[H", "home"),
    ("\u{1b}[F", "end"),
    ("\u{1b}[1~", "home"),
    ("\u{1b}[4~", "end"),
    ("\r", "enter"),
    ("\n", "enter"),
    ("\u{3}", "ctrl-c"),
    ("\u{6}", "pgdn"),
    ("\u{2}", "pgup"),
    ("\u{4}", "halfdown"),
    ("\u{15}", "halfup"),
];

fn key_named(sequence: &str) -> Option<&'static str> {
    NAMED
        .iter()
        .find(|(known, _)| *known == sequence)
        .map(|(_, name)| *name)
}

/// One SGR mouse report, `ESC [ < button ; col ; row (M|m)`, and the bytes it took.
fn mouse_at(rest: &str) -> Option<(Option<Input>, usize)> {
    let body = rest.strip_prefix("\u{1b}[<")?;
    let end = body.find(['M', 'm'])?;
    let release = body.get(end..)?.starts_with('m');
    let mut fields = body.get(..end)?.split(';');
    let mut number = || -> Option<i64> {
        let text = fields.next()?;

        (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| text.parse::<i64>().unwrap_or(i64::MAX))
    };
    let (button, col, row) = (number()?, number()?, number()?);

    if fields.next().is_some() {
        return None;
    }

    let used = end.saturating_add(4);
    let at = (col.saturating_sub(1), row.saturating_sub(1));
    let left = button & !(4 | 8 | 16 | 32) == 0;
    let input = if button == 64 || button == 65 {
        Some(Input::Wheel(if button == 64 {
            -WHEEL_LINES
        } else {
            WHEEL_LINES
        }))
    } else if left && release {
        Some(Input::Release {
            col: at.0,
            row: at.1,
        })
    } else if left && button & 32 != 0 {
        Some(Input::Drag {
            col: at.0,
            row: at.1,
        })
    } else if left {
        Some(Input::Click {
            col: at.0,
            row: at.1,
        })
    } else {
        None
    };

    Some((input, used))
}

/// Byte length of the control sequence `rest` starts with: `ESC [`, parameters, intermediates, a final byte.
fn csi_len(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix("\u{1b}[")?;
    let mut length = 2_usize;
    let mut bytes = body.bytes().peekable();

    while bytes
        .next_if(|byte| byte.is_ascii_digit() || matches!(byte, b';' | b'?'))
        .is_some()
    {
        length = length.saturating_add(1);
    }

    while bytes.next_if(|byte| (b' '..=b'/').contains(byte)).is_some() {
        length = length.saturating_add(1);
    }

    bytes
        .next_if(|byte| (b'@'..=b'~').contains(byte))
        .map(|_| length.saturating_add(1))
}

/// Reads a chunk from a raw terminal: keys, wheel notches and left-button events.
pub(crate) fn decode(data: &str) -> Vec<Input> {
    let mut out = Vec::new();
    let mut rest = data;

    while !rest.is_empty() {
        if let Some((input, used)) = mouse_at(rest) {
            out.extend(input);
            rest = rest.get(used..).unwrap_or_default();
            continue;
        }

        let named = NAMED
            .iter()
            .find(|(known, _)| known.len() > 1 && rest.starts_with(known))
            .map(|(known, name)| (known.len(), *name));

        if let Some((length, name)) = named {
            out.push(Input::Key(name.to_owned()));
            rest = rest.get(length..).unwrap_or_default();
            continue;
        }

        if rest.starts_with(ESC) {
            if rest.len() == 1 {
                out.push(Input::Key("escape".to_owned()));
            }

            rest = rest.get(csi_len(rest).unwrap_or(1)..).unwrap_or_default();
            continue;
        }

        let Some(letter) = rest.chars().next() else {
            break;
        };
        let text = letter.to_string();

        out.push(Input::Key(key_named(&text).map_or(text, str::to_owned)));
        rest = rest.get(letter.len_utf8()..).unwrap_or_default();
    }

    out
}
