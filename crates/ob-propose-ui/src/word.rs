//! Word-level marks inside a changed line (`src/word-diff.ts`): a removed line and the added line that replaced it are split into words
//! and the words they share are told from the words that changed.

use std::sync::LazyLock;

use regex::Regex;

use crate::text::{BOLD, DIM, RESET};

/// A run of text and whether it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Seg {
    pub text: String,
    pub changed: bool,
}

/// The segments of the old line and of the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WordPair {
    pub old: Vec<Seg>,
    pub new: Vec<Seg>,
}

/// Longer lines than this many words are shown whole: the comparison is quadratic.
const MAX_WORDS: usize = 300;

static TOKEN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"\s+|[\p{L}\p{N}_]+|[^\s\p{L}\p{N}_]").ok());

fn is_blank(token: &str) -> bool {
    !token.is_empty() && token.chars().all(char::is_whitespace)
}

fn tokens(text: &str) -> Vec<&str> {
    TOKEN.as_ref().map_or_else(Vec::new, |found| {
        found.find_iter(text).map(|hit| hit.as_str()).collect()
    })
}

/// Marks the tokens outside `kept` as changed, merges neighbours, and folds a blank between two changes into them.
fn to_segs(parts: &[&str], kept: &[bool]) -> Vec<Seg> {
    let mut marks: Vec<(String, bool)> = parts
        .iter()
        .enumerate()
        .map(|(index, text)| {
            (
                (*text).to_owned(),
                !kept.get(index).copied().unwrap_or(false),
            )
        })
        .collect();

    for index in 0..marks.len() {
        let before = index
            .checked_sub(1)
            .and_then(|prior| marks.get(prior))
            .is_some_and(|mark| mark.1);
        let after = marks
            .get(index.saturating_add(1))
            .is_some_and(|mark| mark.1);

        if let Some(mark) = marks.get_mut(index)
            && !mark.1
            && is_blank(&mark.0)
            && before
            && after
        {
            mark.1 = true;
        }
    }

    let mut out: Vec<Seg> = Vec::new();

    for (text, changed) in marks {
        match out.last_mut() {
            Some(last) if last.changed == changed => last.text.push_str(&text),
            _ => out.push(Seg { text, changed }),
        }
    }

    out
}

fn size(parts: &[&str]) -> usize {
    parts
        .iter()
        .filter(|part| !is_blank(part))
        .map(|part| part.encode_utf16().count())
        .sum()
}

/// The longest-common-subsequence table of two token lists, row-major with `new.len() + 1` columns.
fn lcs_table(old: &[&str], new: &[&str]) -> Vec<usize> {
    let width = new.len().saturating_add(1);
    let mut table = vec![0_usize; old.len().saturating_add(1).saturating_mul(width)];
    let at = |row: usize, column: usize| row.saturating_mul(width).saturating_add(column);

    for row in (0..old.len()).rev() {
        for column in (0..new.len()).rev() {
            let below = table
                .get(at(row.saturating_add(1), column))
                .copied()
                .unwrap_or(0);
            let right = table
                .get(at(row, column.saturating_add(1)))
                .copied()
                .unwrap_or(0);
            let value = if old.get(row) == new.get(column) {
                table
                    .get(at(row.saturating_add(1), column.saturating_add(1)))
                    .copied()
                    .unwrap_or(0)
                    .saturating_add(1)
            } else {
                below.max(right)
            };

            if let Some(slot) = table.get_mut(at(row, column)) {
                *slot = value;
            }
        }
    }

    table
}

fn keep(flags: &mut [bool], index: usize) {
    if let Some(flag) = flags.get_mut(index) {
        *flag = true;
    }
}

/// Which tokens of each list the common subsequence keeps, and how many non-blank characters they share.
fn walk(old: &[&str], new: &[&str]) -> (Vec<bool>, Vec<bool>, usize) {
    let width = new.len().saturating_add(1);
    let table = lcs_table(old, new);
    let at = |row: usize, column: usize| row.saturating_mul(width).saturating_add(column);
    let mut kept_old = vec![false; old.len()];
    let mut kept_new = vec![false; new.len()];
    let mut shared = 0_usize;
    let (mut row, mut column) = (0_usize, 0_usize);

    while row < old.len() && column < new.len() {
        if old.get(row) == new.get(column) {
            keep(&mut kept_old, row);
            keep(&mut kept_new, column);

            let token = old.get(row).copied().unwrap_or("");

            if !is_blank(token) {
                shared = shared.saturating_add(token.encode_utf16().count());
            }

            row = row.saturating_add(1);
            column = column.saturating_add(1);
        } else if table
            .get(at(row.saturating_add(1), column))
            .copied()
            .unwrap_or(0)
            >= table
                .get(at(row, column.saturating_add(1)))
                .copied()
                .unwrap_or(0)
        {
            row = row.saturating_add(1);
        } else {
            column = column.saturating_add(1);
        }
    }

    (kept_old, kept_new, shared)
}

/// The words two versions of a line share and the words that changed; none when the lines are too long or too unlike to read as an edit.
#[must_use]
pub(crate) fn word_segments(before: &str, after: &str) -> Option<WordPair> {
    let old = tokens(before);
    let new = tokens(after);

    if old.len() > MAX_WORDS || new.len() > MAX_WORDS {
        return None;
    }

    let (kept_old, kept_new, shared) = walk(&old, &new);

    // a pair sharing less than two fifths of its words is a different line, not an edit of one
    if shared == 0 || shared.saturating_mul(5) < size(&old).max(size(&new)).saturating_mul(2) {
        return None;
    }

    Some(WordPair {
        old: to_segs(&old, &kept_old),
        new: to_segs(&new, &kept_new),
    })
}

/// `segs` in colour `sgr` (an escape sequence): the changed words bold, the words around them dim.
#[must_use]
pub(crate) fn paint_segs(segs: &[Seg], sgr: &str) -> String {
    segs.iter()
        .map(|seg| {
            format!(
                "{sgr}{}{}{RESET}",
                if seg.changed { BOLD } else { DIM },
                seg.text
            )
        })
        .collect::<Vec<String>>()
        .concat()
}
