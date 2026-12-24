//! What really changed in one hunk, from the tokens of both sides: the lines that differ, those that differ only in
//! comments, and the changed tokens on each line. Pure, and `None` for a hunk the scanner cannot lex.

use std::collections::{HashMap, HashSet};

use crate::js::{indent_of, trim};
use crate::syntax::{Feature, Syntax, lex};
use crate::types::{DiffLine, Hunk, LineKind, Token, TokenKind};

/// Above this many token pairs a block is not aligned and all of it counts as changed, which shows it.
const MAX_CELLS: usize = 250_000;

/// The facts of one hunk, keyed by the 1-based line number on each side.
#[derive(Debug, Default)]
pub(crate) struct Facts {
    pub(crate) old_changed: HashSet<usize>,
    pub(crate) new_changed: HashSet<usize>,
    /// Changed lines whose code is the same as one line of the other side.
    pub(crate) old_comment: HashSet<usize>,
    pub(crate) new_comment: HashSet<usize>,
    /// The changed tokens on each line, in order: what the cross-block kinds read.
    pub(crate) old_tokens: HashMap<usize, Vec<Token>>,
    pub(crate) new_tokens: HashMap<usize, Vec<Token>>,
}

/// One token of a block, the line it sits on and the line of the token it pairs with.
struct Placed {
    line: usize,
    token: Token,
    partner: Option<usize>,
}

/// Every line of one side with its tokens.
type Lexed<'a> = Vec<(&'a DiffLine, Vec<Token>)>;

fn side(syntax: Syntax, hunk: &Hunk, skip: LineKind) -> Option<Lexed<'_>> {
    let lines: Vec<&DiffLine> = hunk.lines.iter().filter(|line| line.kind != skip).collect();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    let tokens = lex(syntax, &texts)?;

    Some(lines.into_iter().zip(tokens).collect())
}

/// The tokens of the changed lines, in blocks split at the context lines.
fn blocks(syntax: Syntax, lexed: Lexed<'_>) -> Vec<Vec<Placed>> {
    let mut blocks = vec![Vec::new()];

    for (line, mut tokens) in lexed {
        if line.kind == LineKind::Context {
            blocks.push(Vec::new());
            continue;
        }

        if syntax.has(Feature::Indent) && !tokens.is_empty() {
            tokens.insert(
                0,
                Token {
                    text: format!("⇥{}", indent_of(&line.text)),
                    kind: TokenKind::Delimiter,
                },
            );
        }

        if line.text.ends_with('\r') {
            tokens.push(Token {
                text: "␍".to_owned(),
                kind: TokenKind::Delimiter,
            });
        }

        if let Some(block) = blocks.last_mut() {
            block.extend(tokens.into_iter().map(|token| Placed {
                line: line.no,
                token,
                partner: None,
            }));
        }
    }

    blocks
}

/// The longest common subsequence lengths of every pair of suffixes, one row per old token and one past the end.
fn suffix_lengths(old: &[Placed], new: &[Placed]) -> Vec<Vec<u32>> {
    let width = new.len().saturating_add(1);
    let mut rows = vec![vec![0_u32; width]];

    for from in old.iter().rev() {
        let below = rows.last().map_or(&[][..], Vec::as_slice);
        let mut row = vec![0_u32; width];
        let mut right = 0_u32;

        for (at, (slot, to)) in row.iter_mut().zip(new).enumerate().rev() {
            right = if from.token == to.token {
                below
                    .get(at.saturating_add(1))
                    .map_or(1, |diagonal| diagonal.saturating_add(1))
            } else {
                below.get(at).copied().unwrap_or(0).max(right)
            };
            *slot = right;
        }
        rows.push(row);
    }
    rows.reverse();

    rows
}

const fn pair(old: &mut Placed, new: &mut Placed) {
    old.partner = Some(new.line);
    new.partner = Some(old.line);
}

/// Pairs the equal tokens of the two sides of a block.
fn align(old: &mut [Placed], new: &mut [Placed]) {
    if old.len().saturating_mul(new.len()) > MAX_CELLS {
        return;
    }
    let lengths = suffix_lengths(old, new);
    let at = |row: usize, col: usize| {
        lengths
            .get(row)
            .and_then(|cells| cells.get(col))
            .copied()
            .unwrap_or(0)
    };
    let (mut row, mut col) = (0_usize, 0_usize);

    while let (Some(from), Some(to)) = (old.get_mut(row), new.get_mut(col)) {
        if from.token == to.token {
            pair(from, to);
            row = row.saturating_add(1);
            col = col.saturating_add(1);
        } else if at(row.saturating_add(1), col) >= at(row, col.saturating_add(1)) {
            row = row.saturating_add(1);
        } else {
            col = col.saturating_add(1);
        }
    }
}

/// How many tokens, and how many that are not comments, each line holds.
fn counts(side: &[Placed]) -> HashMap<usize, (usize, usize)> {
    let mut counts: HashMap<usize, (usize, usize)> = HashMap::new();

    for placed in side {
        let (all, code) = counts.entry(placed.line).or_default();
        *all = all.saturating_add(1);

        if placed.token.kind != TokenKind::Comment {
            *code = code.saturating_add(1);
        }
    }

    counts
}

/// Whether the tokens pair one to one with those of a single line that has `theirs` of them.
fn one_line<'a>(
    mut tokens: impl Iterator<Item = &'a Placed>,
    mine: usize,
    theirs: impl Fn(usize) -> usize,
) -> bool {
    let Some(target) = tokens.next().and_then(|first| first.partner) else {
        return false;
    };

    theirs(target) == mine && tokens.all(|placed| placed.partner == Some(target))
}

/// Records what one side of a block changed.
fn record(
    side: &[Placed],
    other: &HashMap<usize, (usize, usize)>,
    changed: &mut HashSet<usize>,
    comment: &mut HashSet<usize>,
    tokens: &mut HashMap<usize, Vec<Token>>,
) {
    let mine = counts(side);

    for line in side.chunk_by(|left, right| left.line == right.line) {
        let Some((no, (all, code))) = line
            .first()
            .and_then(|first| Some((first.line, *mine.get(&first.line)?)))
        else {
            continue;
        };
        tokens.insert(
            no,
            line.iter()
                .filter(|placed| placed.partner.is_none())
                .map(|placed| placed.token.clone())
                .collect(),
        );

        if one_line(line.iter(), all, |at| {
            other.get(&at).map_or(0, |found| found.0)
        }) {
            continue;
        }
        changed.insert(no);
        let same_code = code == 0
            || one_line(
                line.iter()
                    .filter(|placed| placed.token.kind != TokenKind::Comment),
                code,
                |at| other.get(&at).map_or(0, |found| found.1),
            );

        if same_code {
            comment.insert(no);
        }
    }
}

/// The facts of a hunk, or `None` when either side cannot be lexed.
pub(crate) fn facts_of(syntax: Syntax, hunk: &Hunk) -> Option<Facts> {
    let old = blocks(syntax, side(syntax, hunk, LineKind::Added)?);
    let new = blocks(syntax, side(syntax, hunk, LineKind::Removed)?);
    let mut facts = Facts::default();

    // a blank line has no tokens to pair: it stays on show, since dropping it would run new code together
    for line in hunk.lines.iter().filter(|line| trim(&line.text).is_empty()) {
        match line.kind {
            LineKind::Removed => facts.old_changed.insert(line.no),
            LineKind::Added => facts.new_changed.insert(line.no),
            LineKind::Context => false,
        };
    }

    // both sides split at the same context lines, so their blocks line up
    for (mut gone, mut came) in old.into_iter().zip(new) {
        align(&mut gone, &mut came);
        let (before, after) = (counts(&gone), counts(&came));
        record(
            &gone,
            &after,
            &mut facts.old_changed,
            &mut facts.old_comment,
            &mut facts.old_tokens,
        );
        record(
            &came,
            &before,
            &mut facts.new_changed,
            &mut facts.new_comment,
            &mut facts.new_tokens,
        );
    }

    Some(facts)
}
