//! Styling and measuring for the interactive panes: twin of the helpers in `src/term.ts` and `src/diff-viewer.ts`.

pub(crate) const ESC: char = '\u{1b}';

/// Alternate screen, hidden cursor, SGR mouse reporting.
pub(crate) const ENTER_SCREEN: &str =
    "\u{1b}[?1049h\u{1b}[?25l\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h";
pub(crate) const LEAVE_SCREEN: &str =
    "\u{1b}[?1002l\u{1b}[?1000l\u{1b}[?1006l\u{1b}[?25h\u{1b}[?1049l";

const RESET: &str = "\u{1b}[0m";

pub(crate) fn inverse(text: &str) -> String {
    format!("{ESC}[7m{text}{RESET}")
}

pub(crate) fn dim(text: &str) -> String {
    format!("{ESC}[2m{text}{RESET}")
}

pub(crate) fn bold(text: &str) -> String {
    format!("{ESC}[1m{text}{RESET}")
}

/// The colours the panes use, as their SGR parameters.
#[derive(Clone, Copy)]
pub(crate) enum Color {
    Blue,
    Cyan,
    Green,
    Grey,
    Purple,
    Yellow,
}

impl Color {
    const fn code(self) -> &'static str {
        match self {
            Self::Blue => "34",
            Self::Cyan => "36",
            Self::Green => "32",
            Self::Grey => "38;5;245",
            Self::Purple => "35",
            Self::Yellow => "33",
        }
    }
}

pub(crate) fn colorize(text: &str, color: Color) -> String {
    format!("{ESC}[{}m{text}{RESET}", color.code())
}

/// Emoji below U+1F000 that terminals draw two columns wide.
const WIDE_BMP: [u32; 7] = [0x231b, 0x23f3, 0x2705, 0x2753, 0x274c, 0x26aa, 0x26ab];

const fn is_private_use(code: u32) -> bool {
    (code >= 0xe000 && code <= 0xf8ff) || code >= 0xf0000
}

/// Columns one code point takes: 2 for emoji, 0 for variation selectors and joiners, else 1.
fn char_width(letter: char) -> usize {
    let code = u32::from(letter);

    if code == 0xfe0f || code == 0x200d {
        0
    } else if is_private_use(code) {
        1
    } else if code >= 0x1f000 || WIDE_BMP.contains(&code) {
        2
    } else {
        1
    }
}

/// Terminal columns `text` takes (no escape sequences).
pub(crate) fn text_width(text: &str) -> usize {
    text.chars().fold(0_usize, |sum, letter| {
        sum.saturating_add(char_width(letter))
    })
}

/// `text` padded with spaces to `width` columns by display width.
pub(crate) fn cell(text: &str, width: usize) -> String {
    format!(
        "{text}{}",
        " ".repeat(width.saturating_sub(text_width(text)))
    )
}

/// Whether a code point is a control character other than tab and newline, or a bidi or line-separator character.
fn is_unsafe(letter: char) -> bool {
    let code = u32::from(letter);
    let control = code <= 0x1f || (0x7f..=0x9f).contains(&code);

    (control && code != 0x09 && code != 0x0a)
        || [0x61c, 0x200e, 0x200f, 0x2028, 0x2029].contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2066..=0x2069).contains(&code)
}

/// Whether `token` is one SGR parameter the panes allow: colour and weight only.
fn plain_param(token: &str) -> bool {
    let digits = !token.is_empty() && token.bytes().all(|byte| byte.is_ascii_digit());
    let value = token.parse::<u32>().unwrap_or(u32::MAX);

    digits
        && token.len() <= 3
        && (matches!(value, 0 | 1 | 2 | 3 | 4 | 22 | 23 | 24 | 27)
            || (30..=37).contains(&value)
            || value == 39
            || (40..=47).contains(&value)
            || value == 49
            || (90..=97).contains(&value)
            || (100..=107).contains(&value))
        && (token == "0" || !token.starts_with('0'))
}

fn small_number(token: &str) -> bool {
    (1..=3).contains(&token.len()) && token.bytes().all(|byte| byte.is_ascii_digit())
}

/// The rest of a `38` or `48` colour: `5;n` or `2;r;g;b`.
fn extended_colour<'a>(tokens: &mut impl Iterator<Item = &'a str>) -> Option<()> {
    let wanted = match tokens.next()? {
        "5" => 1,
        "2" => 3,
        _ => return None,
    };

    (0..wanted)
        .all(|_| tokens.next().is_some_and(small_number))
        .then_some(())
}

/// Byte length of the colour sequence `rest` starts with, when it starts with one.
fn sgr_len(rest: &str) -> Option<usize> {
    let body = rest.strip_prefix("\u{1b}[")?;
    let end = body.find('m')?;
    let params = body.get(..end)?;

    if !params.is_empty() {
        let mut tokens = params.split(';').peekable();

        while let Some(token) = tokens.next() {
            let last_blank = token.is_empty() && tokens.peek().is_none();

            if token == "38" || token == "48" {
                extended_colour(&mut tokens)?;
            } else if !(plain_param(token) || last_blank) {
                return None;
            }
        }
    }

    Some(end.saturating_add(3))
}

/// `text` cut to `width` visible columns, colour sequences kept whole and not counted; unsafe characters dropped.
pub(crate) fn clip_ansi(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;
    let mut rest = text;

    while let Some(letter) = rest.chars().next() {
        if letter == ESC {
            let length = sgr_len(rest);

            if let Some(found) = length.and_then(|count| rest.get(..count)) {
                out.push_str(found);
            }

            rest = rest.get(length.unwrap_or(1)..).unwrap_or_default();
            continue;
        }

        rest = rest.get(letter.len_utf8()..).unwrap_or_default();

        if is_unsafe(letter) {
            continue;
        }

        let columns = char_width(letter);

        if used.saturating_add(columns) > width {
            break;
        }

        out.push(letter);
        used = used.saturating_add(columns);
    }

    out.push_str(RESET);
    out
}
