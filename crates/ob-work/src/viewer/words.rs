//! Word-level marks inside a changed line, as `src/word-diff.ts`: a removed line and the added line that replaced it are split
//! into words, and the words they share are told from the words that changed.

use std::sync::OnceLock;

use regress::Regex;

use super::term::{BOLD, DIM, RESET};

/// One run of a line, changed or shared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Seg {
    pub(super) text: String,
    pub(super) changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WordPair {
    pub(super) old: Vec<Seg>,
    pub(super) new: Vec<Seg>,
}

/// Longer lines than this many words are shown whole: the comparison is quadratic.
const MAX_WORDS: usize = 300;

/// A pair sharing less than this part of its words (in tenths) is a different line, not an edit of one.
const MIN_SHARED_TENTHS: usize = 4;

fn is_blank(text: &str) -> bool {
    !text.is_empty() && text.chars().all(char::is_whitespace)
}

/// A word character as the TypeScript tokenizer's `[\p{L}\p{N}_]` reads it: `char::is_alphanumeric` also takes the alphabetic marks.
fn is_word(ch: char) -> bool {
    static WORD: OnceLock<Option<Regex>> = OnceLock::new();

    if ch.is_ascii() {
        return ch.is_ascii_alphanumeric() || ch == '_';
    }
    let mut buf = [0_u8; 4];

    WORD.get_or_init(|| Regex::with_flags(r"^[\p{L}\p{N}_]$", "u").ok())
        .as_ref()
        .map_or_else(|| ch.is_alphanumeric(), |word| word.find(ch.encode_utf8(&mut buf)).is_some())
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

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Marks the tokens outside the kept set as changed, merges neighbours, and folds a blank between two changes into them.
fn to_segs(toks: &[&str], kept: &[bool]) -> Vec<Seg> {
    let mut changed: Vec<bool> = (0..toks.len())
        .map(|at| !kept.get(at).copied().unwrap_or(false))
        .collect();

    for (at, token) in toks.iter().enumerate() {
        let before = at.checked_sub(1).and_then(|prev| changed.get(prev)).copied();
        let after = changed.get(at.saturating_add(1)).copied();

        if changed.get(at).copied() == Some(false)
            && is_blank(token)
            && before == Some(true)
            && after == Some(true)
            && let Some(slot) = changed.get_mut(at)
        {
            *slot = true;
        }
    }
    let mut out: Vec<Seg> = Vec::new();

    for (token, flag) in toks.iter().zip(changed) {
        match out.last_mut() {
            Some(last) if last.changed == flag => last.text.push_str(token),
            _ => out.push(Seg {
                text: (*token).to_owned(),
                changed: flag,
            }),
        }
    }

    out
}

/// The longest-common-subsequence table, row-major over (a.len + 1) x (b.len + 1).
fn lcs_table(first: &[&str], second: &[&str]) -> Vec<usize> {
    let cols = second.len().saturating_add(1);
    let mut table = vec![0_usize; first.len().saturating_add(1).saturating_mul(cols)];
    let cell = |table: &[usize], row: usize, col: usize| {
        table.get(row.saturating_mul(cols).saturating_add(col)).copied().unwrap_or(0)
    };

    for row in (0..first.len()).rev() {
        for col in (0..second.len()).rev() {
            let value = if first.get(row) == second.get(col) {
                cell(&table, row.saturating_add(1), col.saturating_add(1)).saturating_add(1)
            } else {
                cell(&table, row.saturating_add(1), col).max(cell(&table, row, col.saturating_add(1)))
            };

            if let Some(slot) = table.get_mut(row.saturating_mul(cols).saturating_add(col)) {
                *slot = value;
            }
        }
    }

    table
}

fn mark(kept: &mut [bool], at: usize) {
    if let Some(slot) = kept.get_mut(at) {
        *slot = true;
    }
}

/// The words two versions of a line share and the words that changed; None when the lines are too long or too unlike to read as an edit.
pub(super) fn word_segments(before: &str, after: &str) -> Option<WordPair> {
    let first = tokens(before);
    let second = tokens(after);

    if first.len() > MAX_WORDS || second.len() > MAX_WORDS {
        return None;
    }
    let table = lcs_table(&first, &second);
    let cols = second.len().saturating_add(1);
    let cell = |row: usize, col: usize| table.get(row.saturating_mul(cols).saturating_add(col)).copied().unwrap_or(0);
    let mut kept_first = vec![false; first.len()];
    let mut kept_second = vec![false; second.len()];
    let mut shared = 0_usize;
    let (mut row, mut col) = (0_usize, 0_usize);

    while let (Some(left), Some(right)) = (first.get(row), second.get(col)) {
        if left == right {
            mark(&mut kept_first, row);
            mark(&mut kept_second, col);

            if !is_blank(left) {
                shared = shared.saturating_add(utf16_len(left));
            }
            row = row.saturating_add(1);
            col = col.saturating_add(1);
        } else if cell(row.saturating_add(1), col) >= cell(row, col.saturating_add(1)) {
            row = row.saturating_add(1);
        } else {
            col = col.saturating_add(1);
        }
    }
    let size = |toks: &[&str]| -> usize {
        toks.iter().filter(|token| !is_blank(token)).map(|token| utf16_len(token)).sum()
    };
    let longest = size(&first).max(size(&second));

    // shared < 0.4 * longest, in integers
    if shared == 0 || shared.saturating_mul(10) < MIN_SHARED_TENTHS.saturating_mul(longest) {
        return None;
    }

    Some(WordPair {
        old: to_segs(&first, &kept_first),
        new: to_segs(&second, &kept_second),
    })
}

/// The segments in a colour (an escape sequence): the changed words bold, the words around them dim.
pub(super) fn paint_segs(segs: &[Seg], sgr: &str) -> String {
    segs.iter().fold(String::new(), |mut out, seg| {
        out.push_str(sgr);
        out.push_str(if seg.changed { BOLD } else { DIM });
        out.push_str(&seg.text);
        out.push_str(RESET);
        out
    })
}
