//! The viewer's word split for the shared word-level marks.

pub(super) use ob_termtext::{Seg, WordPair, paint_segs};

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Runs of blanks, runs of word characters, and every other character alone.
fn tokens(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut chars = text.char_indices().peekable();

    while let Some((at, ch)) = chars.next() {
        let same: fn(char) -> bool = if ch.is_whitespace() {
            char::is_whitespace
        } else if is_word(ch) {
            is_word
        } else {
            out.extend(text.get(at..at.saturating_add(ch.len_utf8())));
            continue;
        };
        let mut end = at.saturating_add(ch.len_utf8());

        while let Some((next, following)) = chars.peek().copied() {
            if !same(following) {
                break;
            }
            end = next.saturating_add(following.len_utf8());
            chars.next();
        }
        out.extend(text.get(at..end));
    }

    out
}

/// The words two versions of a line share and the words that changed; None when the lines are too long or too unlike to read as an edit.
pub(super) fn word_segments(before: &str, after: &str) -> Option<WordPair> {
    ob_termtext::word_segments(&tokens(before), &tokens(after))
}
