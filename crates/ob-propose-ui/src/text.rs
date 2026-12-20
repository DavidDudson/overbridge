//! Terminal text: widths, clipping and frames (`src/term.ts`, `clipAnsi` in `src/viewer-input.ts`).

use std::sync::LazyLock;

use regex::Regex;

pub(crate) const ESC: char = '\u{1b}';
pub(crate) const RESET: &str = "\u{1b}[0m";
pub(crate) const BOLD: &str = "\u{1b}[1m";
pub(crate) const DIM: &str = "\u{1b}[2m";
pub(crate) const ENTER_SCREEN: &str =
    "\u{1b}[?1049h\u{1b}[?25l\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h";
pub(crate) const LEAVE_SCREEN: &str =
    "\u{1b}[?1002l\u{1b}[?1000l\u{1b}[?1006l\u{1b}[?25h\u{1b}[?1049l";

/// `text` in bold.
#[must_use]
pub(crate) fn bold(text: &str) -> String {
    format!("{BOLD}{text}{RESET}")
}

/// `text` dimmed.
#[must_use]
pub(crate) fn dim(text: &str) -> String {
    format!("{DIM}{text}{RESET}")
}

/// `text` in the SGR colour `code`.
#[must_use]
pub(crate) fn colorize(text: &str, code: &str) -> String {
    format!("{ESC}[{code}m{text}{RESET}")
}

pub(crate) const RED: &str = "31";
pub(crate) const GREEN: &str = "32";
pub(crate) const CYAN: &str = "36";

const WIDE_BMP: [u32; 7] = [0x231b, 0x23f3, 0x2705, 0x2753, 0x274c, 0x26aa, 0x26ab];

const fn is_private_use(code: u32) -> bool {
    (code >= 0xe000 && code <= 0xf8ff) || code >= 0xf0000
}

/// Columns one character takes: 2 for emoji, 0 for variation selectors and joiners, else 1.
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
#[must_use]
pub(crate) fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

const fn is_control(code: u32) -> bool {
    code <= 0x1f || (code >= 0x7f && code <= 0x9f)
}

/// A control character other than tab and newline, or a bidi or line-separator character that reorders or breaks a line.
#[must_use]
pub(crate) fn is_unsafe(letter: char) -> bool {
    let code = u32::from(letter);

    (is_control(code) && code != 0x09 && code != 0x0a)
        || [0x61c, 0x200e, 0x200f, 0x2028, 0x2029].contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2066..=0x2069).contains(&code)
}

/// `text` with every control character but tab shown as a dot: text from the agent must not move the cursor, hide itself or recolour the screen.
#[must_use]
pub(crate) fn safe(text: &str) -> String {
    text.chars()
        .map(|letter| {
            let code = u32::from(letter);

            if (code < 32 && letter != '\t') || (127..160).contains(&code) {
                '·'
            } else {
                letter
            }
        })
        .collect()
}

/// Colour and weight only: no conceal, reverse or blink, so a file cannot hide or fake diff content.
static SGR_PARTS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        "0",
        "1",
        "2",
        "3",
        "4",
        "22",
        "23",
        "24",
        "27",
        "3[0-79]",
        "4[0-79]",
        "9[0-7]",
        "10[0-7]",
        r"[34]8;5;\d{1,3}",
        r"[34]8;2;\d{1,3};\d{1,3};\d{1,3}",
    ]
    .iter()
    .filter_map(|part| Regex::new(&format!("^(?:{part})")).ok())
    .collect()
});

/// The length of the colour sequence that starts `text` (which begins with the escape), none when it is not an allowed one.
fn sgr_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix(ESC)?.strip_prefix('[')?;
    let mut used = 0_usize;

    loop {
        let rest = body.get(used..)?;

        if rest.starts_with('m') {
            return Some(used.saturating_add(3));
        }

        let taken = SGR_PARTS.iter().find_map(|part| {
            let found = part.find(rest)?;
            let after = rest.get(found.end()..)?;

            (after.starts_with(';') || after.starts_with('m')).then(|| {
                found
                    .end()
                    .saturating_add(usize::from(after.starts_with(';')))
            })
        })?;

        used = used.saturating_add(taken);
    }
}

/// `text` cut to `width` visible columns, colour sequences kept whole and not counted; a colour set before the cut is reset. Everything else unsafe is dropped.
#[must_use]
pub(crate) fn clip_ansi(text: &str, width: usize) -> String {
    let mut out = String::new();
    let mut used = 0_usize;
    let mut at = 0_usize;

    while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        let Some(letter) = rest.chars().next() else {
            break;
        };

        if letter == ESC {
            let found = sgr_len(rest);

            if let Some(span) = found.and_then(|count| rest.get(..count)) {
                out.push_str(span);
            }

            at = at.saturating_add(found.unwrap_or(1));

            continue;
        }

        at = at.saturating_add(letter.len_utf8());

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

static SGR_SEQ: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("\u{1b}\\[[0-9;]*m").ok());

/// `row` padded with blanks to `width` columns, so it overwrites everything an earlier, longer row left on its line.
fn pad_row(row: &str, width: usize) -> String {
    let plain = SGR_SEQ.as_ref().map_or_else(
        || row.to_owned(),
        |found| found.replace_all(row, "").into_owned(),
    );
    let short = width.saturating_sub(text_width(&plain));

    if short == 0 {
        return row.to_owned();
    }

    let reset = if row.contains(ESC) { RESET } else { "" };

    format!("{row}{reset}{}", " ".repeat(short))
}

/// Draw `rows` top-down in a `height`-row screen, every row padded to the full width and rows past the end blanked.
#[must_use]
pub(crate) fn frame(rows: &[String], height: usize, width: usize) -> String {
    (0..height)
        .map(|line| {
            format!(
                "{ESC}[{};1H{}",
                line.saturating_add(1),
                pad_row(rows.get(line).map_or("", String::as_str), width)
            )
        })
        .collect::<Vec<String>>()
        .concat()
}
