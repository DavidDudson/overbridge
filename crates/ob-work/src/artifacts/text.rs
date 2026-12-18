//! The string rules of JavaScript the artifact text depends on: UTF-16 lengths and cuts, control stripping and the escape styles.

/// Length in UTF-16 units, as `String.length` counts.
pub(super) fn len16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The first `count` UTF-16 units of `text`, never splitting a character (`slice(0, count)`; a cut astral character is dropped, where JavaScript leaves half of it).
pub(super) fn prefix16(text: &str, count: usize) -> &str {
    let mut used = 0_usize;

    for (at, letter) in text.char_indices() {
        used = used.saturating_add(letter.len_utf16());

        if used > count {
            return text.get(..at).unwrap_or_default();
        }
    }

    text
}

/// C0 and C1 control characters and DEL, which `stripControl` removes.
pub(super) fn is_control(letter: char) -> bool {
    let code = u32::from(letter);

    code <= 0x1f || (0x7f..=0x9f).contains(&code)
}

/// `text` without control characters, so file text cannot move the cursor or spoof a row on the tty.
pub(super) fn strip_control(text: &str) -> String {
    text.chars().filter(|letter| !is_control(*letter)).collect()
}

/// What `String.prototype.trim` removes: Unicode white space and the byte order mark.
pub(super) fn trim(text: &str) -> &str {
    text.trim_matches(|letter: char| letter.is_whitespace() || letter == '\u{feff}')
}

const ESC: &str = "\u{1b}";

pub(super) fn bold(text: &str) -> String {
    format!("{ESC}[1m{text}{ESC}[0m")
}

pub(super) fn dim(text: &str) -> String {
    format!("{ESC}[2m{text}{ESC}[0m")
}

pub(super) fn cyan(text: &str) -> String {
    format!("{ESC}[36m{text}{ESC}[0m")
}

/// Skips the rest of a control sequence whose `ESC [` was read: up to and including its final letter.
fn skip_sequence(chars: &mut impl Iterator<Item = char>) {
    for letter in chars {
        if letter.is_ascii_alphabetic() {
            return;
        }
    }
}

/// `text` without the SGR sequences this module and the kind colours write.
pub(super) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();

    while let Some(letter) = chars.next() {
        if letter == '\u{1b}' && chars.peek() == Some(&'[') {
            chars.next();
            skip_sequence(&mut chars);
        } else {
            out.push(letter);
        }
    }

    out
}

/// The text after `#{1,6}` and the white space that follows it, when a line opens like that.
pub(super) fn after_marks(line: &str) -> Option<&str> {
    let rest = line.trim_start_matches('#');
    let marks = line.len().saturating_sub(rest.len());

    if !(1..=6).contains(&marks) {
        return None;
    }
    let body = rest.trim_start_matches(char::is_whitespace);

    (body.len() < rest.len()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    #[test]
    fn utf16_cuts_never_split_a_character() {
        assert_eq!(len16("a\u{1f600}b"), 4);
        assert_eq!(prefix16("a\u{1f600}b", 2), "a");
        assert_eq!(prefix16("a\u{1f600}b", 3), "a\u{1f600}");
        assert_eq!(prefix16("abc", 10), "abc");
    }

    #[test]
    fn styles_strip_back_to_the_text() {
        assert_eq!(strip_ansi(&cyan(&bold("x"))), "x");
        assert_eq!(strip_ansi(&dim("a b")), "a b");
        assert_eq!(strip_control("a\u{1b}[2Jb\u{85}c"), "a[2Jbc");
    }
}
