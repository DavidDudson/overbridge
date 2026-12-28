use ob_termtext::strip_ansi;

pub(crate) const ESC: char = '\u{1b}';
pub(crate) const RESET: &str = "\u{1b}[0m";
pub(crate) const BOLD: &str = "\u{1b}[1m";
pub(crate) const DIM: &str = "\u{1b}[2m";
pub(crate) const ENTER_SCREEN: &str =
    "\u{1b}[?1049h\u{1b}[?25l\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h\u{1b}[?2004h";
pub(crate) const LEAVE_SCREEN: &str =
    "\u{1b}[?2004l\u{1b}[?1002l\u{1b}[?1000l\u{1b}[?1006l\u{1b}[?25h\u{1b}[?1049l";

#[must_use]
pub(crate) fn bold(text: &str) -> String {
    format!("{BOLD}{text}{RESET}")
}

#[must_use]
pub(crate) fn dim(text: &str) -> String {
    format!("{DIM}{text}{RESET}")
}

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

/// 2 for emoji, 0 for variation selectors and joiners, else 1.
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

#[must_use]
pub(crate) fn text_width(text: &str) -> usize {
    text.chars().map(char_width).sum()
}

const fn is_control(code: u32) -> bool {
    code <= 0x1f || (code >= 0x7f && code <= 0x9f)
}

/// Control characters other than tab and newline, and bidi or line-separator characters, which reorder or break a line.
#[must_use]
pub(crate) fn is_unsafe(letter: char) -> bool {
    let code = u32::from(letter);

    (is_control(code) && code != 0x09 && code != 0x0a)
        || [0x61c, 0x200e, 0x200f, 0x2028, 0x2029].contains(&code)
        || (0x202a..=0x202e).contains(&code)
        || (0x2066..=0x2069).contains(&code)
}

/// Shows every control character but tab as a dot.
///
/// Agent text must not move the cursor, hide itself or recolour the screen.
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

fn is_channel(part: &str) -> bool {
    (1..=3).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
}

const fn is_attribute(part: &str) -> bool {
    matches!(
        part.as_bytes(),
        [b'0'..=b'4']
            | [b'2', b'2'..=b'4' | b'7']
            | [b'3' | b'4', b'0'..=b'7' | b'9']
            | [b'9', b'0'..=b'7']
            | [b'1', b'0', b'0'..=b'7']
    )
}

/// Colour and weight only: no conceal, reverse or blink, so a file cannot hide or fake diff content.
fn is_colour(params: &str) -> bool {
    let list = params.strip_suffix(';').unwrap_or(params);
    let parts: Vec<&str> = list.split(';').collect();
    let mut left = parts.as_slice();

    while !params.is_empty() && !left.is_empty() {
        left = match left {
            ["38" | "48", "5", index, rest @ ..] if is_channel(index) => rest,
            ["38" | "48", "2", red, green, blue, rest @ ..]
                if [red, green, blue].iter().all(|part| is_channel(part)) =>
            {
                rest
            }
            [part, rest @ ..] if is_attribute(part) => rest,
            _ => return false,
        };
    }

    true
}

/// Length of the colour sequence starting `text`; none when it is not an allowed one.
fn sgr_len(text: &str) -> Option<usize> {
    let body = text.strip_prefix(ESC)?.strip_prefix('[')?;
    let (params, _) = body.split_once('m')?;

    is_colour(params).then(|| params.len().saturating_add(3))
}

/// Cuts to `width` visible columns.
///
/// Colour sequences are kept whole and not counted, one set before the cut is reset, other unsafe input is dropped.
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

/// Padded so it overwrites a longer previous row.
fn pad_row(row: &str, width: usize) -> String {
    let plain = strip_ansi(row);
    let short = width.saturating_sub(text_width(&plain));

    if short == 0 {
        return row.to_owned();
    }

    let reset = if row.contains(ESC) { RESET } else { "" };

    format!("{row}{reset}{}", " ".repeat(short))
}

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

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case("\u{1b}[m", Some(3))]
    #[case("\u{1b}[0mx", Some(4))]
    #[case("\u{1b}[1;31m", Some(7))]
    #[case("\u{1b}[1;m", Some(5))]
    #[case("\u{1b}[22;23;24;27m", Some(14))]
    #[case("\u{1b}[39;49;97;107m", Some(15))]
    #[case("\u{1b}[38;5;999;1m", Some(13))]
    #[case("\u{1b}[48;2;1;22;255m", Some(16))]
    #[case("\u{1b}[;m", None)]
    #[case("\u{1b}[;1m", None)]
    #[case("\u{1b}[1;;m", None)]
    #[case("\u{1b}[01m", None)]
    #[case("\u{1b}[7m", None)]
    #[case("\u{1b}[8;31m", None)]
    #[case("\u{1b}[38m", None)]
    #[case("\u{1b}[48;5m", None)]
    #[case("\u{1b}[38;5;1000m", None)]
    #[case("\u{1b}[38;2;1;2m", None)]
    #[case("\u{1b}[108m", None)]
    #[case("\u{1b}[31", None)]
    #[case("\u{1b}]0;tm", None)]
    #[case("31m", None)]
    fn only_colour_and_weight_sequences_have_a_length(
        #[case] text: &str,
        #[case] want: Option<usize>,
    ) {
        assert_eq!(sgr_len(text), want);
    }

    #[rstest]
    #[case("ab", "ab  ")]
    #[case("\u{1b}[31mab\u{1b}[0m", "\u{1b}[31mab\u{1b}[0m\u{1b}[0m  ")]
    #[case("abcd", "abcd")]
    fn a_row_is_padded_by_its_visible_width(#[case] row: &str, #[case] want: &str) {
        assert_eq!(pad_row(row, 4), want);
    }
}
