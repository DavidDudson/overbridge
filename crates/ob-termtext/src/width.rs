use unicode_width::UnicodeWidthChar;

const ELLIPSIS: char = '…';

/// Columns by `unicode-width`: 2 for CJK and emoji, 0 for combining marks and joiners, else 1 (controls and Nerd Font
/// glyphs too).
#[must_use]
pub fn char_width(letter: char) -> usize {
    // Bidi and separator characters keep their column, so a cut never slips one in for free.
    if is_unsafe_code(letter) {
        return 1;
    }

    // Pictographs stay wide: a U+FE0F after a text-style one (🛠️) draws two columns, which a per-character width
    // cannot see.
    if ('\u{1f000}'..='\u{1faff}').contains(&letter) {
        return 2;
    }

    UnicodeWidthChar::width(letter).unwrap_or(1)
}

/// Expects no escape sequences.
#[must_use]
pub fn text_width(text: &str) -> usize {
    text.chars().fold(0_usize, |sum, letter| {
        sum.saturating_add(char_width(letter))
    })
}

/// The longest start of `text` that fits in `width` columns; combining marks stay with their letter.
#[must_use]
pub fn clip(text: &str, width: usize) -> &str {
    let mut used = 0_usize;
    let end = text.char_indices().find_map(|(at, letter)| {
        used = used.saturating_add(char_width(letter));
        (used > width).then_some(at)
    });

    end.and_then(|at| text.get(..at)).unwrap_or(text)
}

/// Pads in front by display width.
#[must_use]
pub fn pad_start(text: &str, width: usize) -> String {
    format!("{}{text}", spaces(width.saturating_sub(text_width(text))))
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
    let kept = clip(text, room);
    let used = text_width(kept);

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

    // A wide character that does not fit is skipped; a narrower one before it may still fit. Combining marks are kept
    // or skipped with the letter they sit on.
    let mut marks: Vec<char> = Vec::new();

    for letter in text.chars().rev() {
        let columns = char_width(letter);

        if columns == 0 {
            marks.push(letter);
            continue;
        }

        if used.saturating_add(columns) <= room {
            kept.append(&mut marks);
            kept.push(letter);
            used = used.saturating_add(columns);
        }

        marks.clear();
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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn cjk_is_two_columns_and_combining_marks_none() {
        let cases = [
            ("界", 2),
            ("A界", 3),
            ("\u{2b50}", 2),
            ("e\u{301}x", 2),
            ("\u{e9}x", 2),
            ("\u{e0b0}", 1),
            ("\u{1f6e0}\u{fe0f}", 2),
        ];

        for (text, want) in cases {
            assert_eq!(text_width(text), want, "{text}");
        }
    }

    #[test]
    fn fitting_two_columns_never_leaves_half_a_character() {
        let cases = [
            ("界", "界", "界"),
            ("A界", "A…", "…A"),
            ("界界", "… ", "… "),
            ("e\u{301}x", "e\u{301}x", "e\u{301}x"),
            ("e\u{301}xy", "e\u{301}…", "…y"),
            ("abe\u{301}", "a…", "…e\u{301}"),
            ("ae\u{301}界", "a…", "…e\u{301}"),
        ];

        for (text, fitted, tail) in cases {
            assert_eq!(fit(text, 2), fitted, "fit {text}");
            assert_eq!(fit_tail(text, 2), tail, "tail {text}");
        }
    }
}
