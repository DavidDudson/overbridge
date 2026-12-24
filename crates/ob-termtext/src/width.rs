/// Emoji below U+1F000 that terminals draw two columns wide.
const WIDE_BMP: [u32; 7] = [0x231b, 0x23f3, 0x2705, 0x2753, 0x274c, 0x26aa, 0x26ab];

const ELLIPSIS: char = '…';

const fn is_private_use(code: u32) -> bool {
    (code >= 0xe000 && code <= 0xf8ff) || code >= 0xf0000
}

/// 2 for emoji, 0 for variation selectors and joiners, else 1 (Nerd Font glyphs too).
#[must_use]
pub fn char_width(letter: char) -> usize {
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

/// Expects no escape sequences.
#[must_use]
pub fn text_width(text: &str) -> usize {
    text.chars().fold(0_usize, |sum, letter| {
        sum.saturating_add(char_width(letter))
    })
}

fn spaces(count: usize) -> String {
    " ".repeat(count)
}

/// Pads by display width, so emoji cells line up.
#[must_use]
pub fn cell(text: &str, width: usize) -> String {
    format!("{text}{}", spaces(width.saturating_sub(text_width(text))))
}

/// Cuts or pads to exactly `width` columns; a cut ends in an ellipsis.
#[must_use]
pub fn fit(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }

    let full = text_width(text);

    if full <= width {
        return format!("{text}{}", spaces(width.saturating_sub(full)));
    }

    let room = width.saturating_sub(1);
    let mut kept = String::new();
    let mut used = 0_usize;

    for letter in text.chars() {
        let columns = char_width(letter);

        if used.saturating_add(columns) > room {
            break;
        }

        kept.push(letter);
        used = used.saturating_add(columns);
    }

    format!("{kept}{ELLIPSIS}{}", spaces(room.saturating_sub(used)))
}

/// Keeps the end visible behind a leading ellipsis, so a prompt's cursor stays on screen.
#[must_use]
pub fn fit_tail(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }

    if text_width(text) <= width {
        return fit(text, width);
    }

    let room = width.saturating_sub(1);
    let mut kept: Vec<char> = Vec::new();
    let mut used = 0_usize;

    // A wide character that does not fit is skipped; a narrower one before it may still fit.
    for letter in text.chars().rev() {
        let columns = char_width(letter);

        if used.saturating_add(columns) <= room {
            kept.push(letter);
            used = used.saturating_add(columns);
        }
    }

    let tail: String = kept.into_iter().rev().collect();

    fit(&format!("{ELLIPSIS}{tail}"), width)
}

const fn is_control_code(code: u32) -> bool {
    code <= 0x1f || (code >= 0x7f && code <= 0x9f)
}

/// Strips control characters, so API text cannot move the cursor or spoof a row.
#[must_use]
pub fn strip_control(text: &str) -> String {
    text.chars()
        .filter(|letter| !is_control_code(u32::from(*letter)))
        .collect()
}

/// Bidi marks.
const BIDI_MARKS: [u32; 3] = [0x61c, 0x200e, 0x200f];
const LINE_SEPARATORS: [u32; 2] = [0x2028, 0x2029];

/// A control character other than tab and newline, or a bidi or line-separator character that reorders or breaks a
/// line.
#[must_use]
pub fn is_unsafe_code(letter: char) -> bool {
    let code = u32::from(letter);

    (is_control_code(code) && code != 0x09 && code != 0x0a)
        || BIDI_MARKS.contains(&code)
        || LINE_SEPARATORS.contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2066..=0x2069).contains(&code)
}

/// Each run of control characters becomes a space; ends are trimmed.
#[must_use]
pub fn flat_line(text: &str) -> String {
    let mut out = String::new();
    let mut in_run = false;

    for letter in text.chars() {
        let code = u32::from(letter);

        // C1 codes stay.
        if code <= 0x1f || code == 0x7f {
            if !in_run {
                out.push(' ');
            }
            in_run = true;
        } else {
            out.push(letter);
            in_run = false;
        }
    }

    out.trim_matches(is_js_space).to_owned()
}

/// JavaScript `trim` keeps U+0085 (Rust strips it) and strips U+FEFF.
fn is_js_space(letter: char) -> bool {
    matches!(u32::from(letter), 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

#[must_use]
pub fn plural(count: usize, noun: &str) -> String {
    format!("{count} {noun}{}", if count == 1 { "" } else { "s" })
}
