//! Keys, wheel notches and left-button events read from a raw terminal with SGR mouse reporting on, as `decodeViewerInput` of
//! `src/diff-viewer.ts`.

/// One decoded input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Input {
    Key(String),
    Wheel(i64),
    Click { col: usize, row: usize },
    Drag { col: usize, row: usize },
    Release { col: usize, row: usize },
}

/// Lines one wheel notch scrolls.
const WHEEL_LINES: i64 = 3;

const ESC: char = '\u{1b}';

/// The named escape sequences, in the order they are tried.
const NAMED: [(&str, &str); 10] = [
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
];

/// The key a single control character names.
const fn control_key(ch: char) -> Option<&'static str> {
    match ch {
        '\r' | '\n' => Some("enter"),
        '\u{3}' => Some("ctrl-c"),
        '\u{6}' => Some("pgdn"),
        '\u{2}' => Some("pgup"),
        '\u{4}' => Some("halfdown"),
        '\u{15}' => Some("halfup"),
        _ => None,
    }
}

/// An SGR mouse report at the start of the text: button, column, row, whether it is a release, and its length.
fn mouse(text: &str) -> Option<(u32, usize, usize, bool, usize)> {
    let body = text.strip_prefix("\u{1b}[<")?;
    let end = body.find(['M', 'm'])?;
    let mut numbers = body.get(..end)?.split(';');
    let mut next = || {
        numbers
            .next()
            .filter(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
    };
    let button: u32 = next()?.parse().ok()?;
    let col: usize = next()?.parse().ok()?;
    let row: usize = next()?.parse().ok()?;

    if next().is_some() {
        return None;
    }

    Some((
        button,
        col,
        row,
        body.get(end..)?.starts_with('m'),
        end.saturating_add(4),
    ))
}

/// One mouse report as an input: a wheel notch or a left button event; None for any other button.
fn decode_mouse(button: u32, col: usize, row: usize, released: bool) -> Option<Input> {
    if button == 64 || button == 65 {
        return Some(Input::Wheel(if button == 64 {
            -WHEEL_LINES
        } else {
            WHEEL_LINES
        }));
    }
    let col = col.saturating_sub(1);
    let row = row.saturating_sub(1);
    let left = button & !(4 | 8 | 16 | 32) == 0;

    if left && released {
        return Some(Input::Release { col, row });
    }

    if left && button & 32 != 0 {
        return Some(Input::Drag { col, row });
    }

    left.then_some(Input::Click { col, row })
}

/// The length of the control sequence the text starts with (ESC [ params intermediates final).
fn csi_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix("\u{1b}[")?;
    let mut length = 0_usize;
    let mut chars = body.chars().peekable();

    while chars
        .next_if(|ch| ch.is_ascii_digit() || matches!(ch, ';' | '?'))
        .is_some()
    {
        length = length.saturating_add(1);
    }

    while chars.next_if(|ch| matches!(ch, ' '..='/')).is_some() {
        length = length.saturating_add(1);
    }
    chars.next_if(|ch| matches!(ch, '@'..='~'))?;

    Some(length.saturating_add(3))
}

/// Reads a chunk from a raw terminal: keys, wheel notches and left-button events.
pub(super) fn decode(data: &str) -> Vec<Input> {
    let mut out = Vec::new();
    let mut rest = data;

    while let Some(ch) = rest.chars().next() {
        if let Some((button, col, row, released, len)) = mouse(rest) {
            out.extend(decode_mouse(button, col, row, released));
            rest = rest.get(len..).unwrap_or_default();
        } else if let Some((seq, name)) = NAMED.iter().find(|(seq, _)| rest.starts_with(seq)) {
            out.push(Input::Key((*name).to_owned()));
            rest = rest.get(seq.len()..).unwrap_or_default();
        } else if ch == ESC {
            if rest.len() == 1 {
                out.push(Input::Key("escape".to_owned()));
            }
            rest = rest.get(csi_len(rest).unwrap_or(1)..).unwrap_or_default();
        } else {
            out.push(Input::Key(
                control_key(ch).map_or_else(|| ch.to_string(), str::to_owned),
            ));
            rest = rest.get(ch.len_utf8()..).unwrap_or_default();
        }
    }

    out
}
