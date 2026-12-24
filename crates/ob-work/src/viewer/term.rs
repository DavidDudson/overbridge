//! Terminal text of the diff viewer: display widths, clipping, and the colour sequences a changed file may carry
//! (a file can hold OSC 52 clipboard writes, title changes and cursor movement, none of which may reach the terminal).

pub(super) const ESC: char = '\u{1b}';
pub(crate) const RESET: &str = "\u{1b}[0m";
pub(super) const RED: &str = "\u{1b}[31m";
pub(super) const GREEN: &str = "\u{1b}[32m";
pub(crate) const BOLD: &str = "\u{1b}[1m";
pub(crate) const DIM: &str = "\u{1b}[2m";

/// Starts a frame that replaces the whole screen: colours reset, no autowrap, every cell blank.
pub(super) const FRAME_START: &str = "\u{1b}[0m\u{1b}[?7l\u{1b}[2J";
/// Ends it: autowrap back on.
pub(super) const FRAME_END: &str = "\u{1b}[?7h";
pub(super) const ENTER_SCREEN: &str =
    "\u{1b}[?1049h\u{1b}[?25l\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h";
pub(super) const LEAVE_SCREEN: &str =
    "\u{1b}[?1002l\u{1b}[?1000l\u{1b}[?1006l\u{1b}[?25h\u{1b}[?1049l";

pub(super) fn dim(text: &str) -> String {
    format!("{DIM}{text}{RESET}")
}

pub(super) fn bold(text: &str) -> String {
    format!("{BOLD}{text}{RESET}")
}

pub(super) fn inverse(text: &str) -> String {
    format!("\u{1b}[7m{text}{RESET}")
}

/// Private use code points: Nerd Font glyphs, one column wide in a Nerd Font Mono.
const fn is_private_use(code: u32) -> bool {
    matches!(code, 0xe000..=0xf8ff) || code >= 0xf0000
}

/// Columns one code point takes: 2 for emoji, 0 for variation selectors and joiners, else 1.
const fn code_width(code: u32) -> usize {
    if matches!(code, 0xfe0f | 0x200d) {
        0
    } else if is_private_use(code) {
        1
    } else if code >= 0x1f000
        || matches!(
            code,
            0x231b | 0x23f3 | 0x2705 | 0x2753 | 0x274c | 0x26aa | 0x26ab
        )
    {
        2
    } else {
        1
    }
}

pub(super) fn char_width(ch: char) -> usize {
    code_width(u32::from(ch))
}

/// Terminal columns the text takes (no escape sequences).
pub(super) fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

/// The text cut or padded to exactly the width in columns; a cut ends in an ellipsis.
pub(crate) fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let full = text_width(text);

    if full <= width {
        return format!("{text}{}", " ".repeat(width.saturating_sub(full)));
    }
    let room = width.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0_usize;

    for ch in text.chars() {
        let next = used.saturating_add(char_width(ch));

        if next > room {
            break;
        }
        out.push(ch);
        used = next;
    }

    format!("{out}…{}", " ".repeat(room.saturating_sub(used)))
}

/// The text in the width keeping its end, which is the part of a path that tells files apart.
pub(super) fn tail_fit(text: &str, width: usize) -> String {
    if text_width(text) <= width {
        return fit(text, width);
    }
    let mut kept = String::new();

    for ch in text.chars().rev() {
        let mut next = String::from("…");
        next.push(ch);
        next.push_str(&kept);

        if text_width(&next) > width {
            break;
        }
        kept.insert(0, ch);
    }

    fit(&format!("…{kept}"), width)
}

/// Whether a character is a control character other than tab and newline, or a bidi or line-separator character.
pub(super) fn is_unsafe(ch: char) -> bool {
    let code = u32::from(ch);

    (is_control(code) && code != 0x09 && code != 0x0a)
        || matches!(
            code,
            0x61c | 0x200e | 0x200f | 0x2028 | 0x2029 | 0x202a..=0x202e | 0x2066..=0x2069
        )
}

const fn is_control(code: u32) -> bool {
    code <= 0x1f || matches!(code, 0x7f..=0x9f)
}

/// The text without control characters, so it cannot move the cursor or spoof a row.
pub(super) fn strip_control(text: &str) -> String {
    text.chars()
        .filter(|ch| !is_control(u32::from(*ch)))
        .collect()
}

fn simple_param(piece: &str) -> bool {
    let Ok(number) = piece.parse::<u32>() else {
        return false;
    };

    piece == number.to_string()
        && matches!(
            number,
            0..=4 | 22..=24 | 27 | 30..=37 | 39..=47 | 49 | 90..=97 | 100..=107
        )
}

fn channel(piece: Option<&str>) -> bool {
    piece.is_some_and(|text| {
        (1..=3).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
    })
}

/// The pieces after a 38 or 48: a palette index, or three colour channels.
fn extended<'text>(pieces: &mut impl Iterator<Item = &'text str>) -> bool {
    match pieces.next() {
        Some("5") => channel(pieces.next()),
        Some("2") => (0..3).all(|_| channel(pieces.next())),
        _ => false,
    }
}

/// Colour and weight only: no conceal, reverse or blink, so a file cannot hide or fake diff content.
fn valid_params(params: &str) -> bool {
    if params.is_empty() {
        return true;
    }
    let mut pieces = params.strip_suffix(';').unwrap_or(params).split(';');

    while let Some(piece) = pieces.next() {
        let good = if matches!(piece, "38" | "48") {
            extended(&mut pieces)
        } else {
            simple_param(piece)
        };

        if !good {
            return false;
        }
    }

    true
}

/// The byte length of the colour sequence the text starts with; None when it starts with anything else.
pub(super) fn sgr_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix("\u{1b}[")?;
    let end = body.find('m')?;

    valid_params(body.get(..end)?).then(|| end.saturating_add(3))
}

/// The text with every escape or control character but the colour sequences removed.
pub(crate) fn sgr_only(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;

    while let Some(ch) = rest.chars().next() {
        let len = if ch == ESC { sgr_len(rest) } else { None };

        if let Some(len) = len {
            out.push_str(rest.get(..len).unwrap_or_default());
            rest = rest.get(len..).unwrap_or_default();
            continue;
        }

        if !is_unsafe(ch) {
            out.push(ch);
        }
        rest = rest.get(ch.len_utf8()..).unwrap_or_default();
    }

    out
}

/// The distance between tab stops.
const TAB_STOP: usize = 8;

/// The text cut to the width in visible columns, colour sequences kept whole and not counted; a colour set before the cut is reset.
pub(super) fn clip_ansi(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;
    let mut rest = text;

    while let Some(ch) = rest.chars().next() {
        if ch == ESC {
            let len = sgr_len(rest);

            out.push_str(len.and_then(|len| rest.get(..len)).unwrap_or_default());
            rest = rest.get(len.unwrap_or(1)..).unwrap_or_default();
            continue;
        }
        rest = rest.get(ch.len_utf8()..).unwrap_or_default();

        // a screen row holds no line break, and a tab is the spaces to its stop, so what is drawn is what is measured and copied
        let (shown, span) = match ch {
            '\t' => (
                " ".repeat(TAB_STOP.saturating_sub(used % TAB_STOP)),
                TAB_STOP.saturating_sub(used % TAB_STOP),
            ),
            '\n' | '\r' => (" ".to_owned(), 1),
            other if is_unsafe(other) => continue,
            other => (other.to_string(), char_width(other)),
        };
        let next = used.saturating_add(span);

        if next > width {
            break;
        }
        out.push_str(&shown);
        used = next;
    }

    out.push_str(RESET);

    out
}

/// Walks the text cell by cell, calling the visitor for every colour sequence (not a character, width 0) and every printable
/// character with its first column and width.
pub(super) fn walk_cells(text: &str, mut each: impl FnMut(&str, bool, usize, usize)) {
    let mut col = 0_usize;
    // where the last printable character began: a zero-width one (a joiner, a variation selector) belongs to it
    let mut last = 0_usize;
    let mut rest = text;

    while let Some(ch) = rest.chars().next() {
        if ch == ESC {
            let len = sgr_len(rest);

            if let Some(seq) = len.and_then(|len| rest.get(..len)) {
                each(seq, false, col, 0);
            }
            rest = rest.get(len.unwrap_or(1)..).unwrap_or_default();
            continue;
        }
        let width = char_width(ch);
        let mut buf = [0_u8; 4];

        if !is_unsafe(ch) {
            each(
                ch.encode_utf8(&mut buf),
                true,
                if width > 0 { col } else { last },
                width,
            );
        }

        if width > 0 {
            last = col;
        }
        col = col.saturating_add(width);
        rest = rest.get(ch.len_utf8()..).unwrap_or_default();
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();

    for chunk in bytes.chunks(3) {
        let group = chunk.iter().enumerate().fold(0_u32, |acc, (at, byte)| {
            acc | (u32::from(*byte) << (16_usize.saturating_sub(at.saturating_mul(8))))
        });

        for at in 0..4_usize {
            if at > chunk.len() {
                out.push('=');
                continue;
            }
            let shift = 18_usize.saturating_sub(at.saturating_mul(6));
            let index = usize::try_from((group >> shift) & 63).unwrap_or(0);

            out.push(char::from(BASE64.get(index).copied().unwrap_or(b'A')));
        }
    }

    out
}

/// The OSC 52 sequence that puts the text on the system clipboard (tmux forwards it with set-clipboard on).
pub(super) fn copy_sequence(text: &str) -> String {
    format!("\u{1b}]52;c;{}\u{7}", base64(text.as_bytes()))
}
