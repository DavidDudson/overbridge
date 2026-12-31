//! What changed in one hunk, from both sides' tokens: differing lines, comment-only ones and changed tokens per line.
//! Pure; `None` for a hunk the scanner cannot lex.

use std::collections::{HashMap, HashSet};

use crate::js::{indent_of, trim};
use crate::syntax::{lex, spanning_text};
use crate::types::{DiffLine, Hunk, LineKind, Token, TokenKind};
use ob_lang::{Feature, Syntax};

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

#[derive(Debug, Default)]
pub(crate) struct Spans {
    old: HashMap<usize, String>,
    new: HashMap<usize, String>,
}

impl Spans {
    pub(crate) fn differ(&self, removed: &[&DiffLine], added: &[&DiffLine]) -> bool {
        let held = |lines: &[&DiffLine], side: &HashMap<usize, String>| {
            lines
                .iter()
                .filter_map(|line| side.get(&line.no))
                .filter(|text| !text.is_empty())
                .cloned()
                .collect::<Vec<_>>()
        };

        held(removed, &self.old) != held(added, &self.new)
    }
}

pub(crate) fn spans_of(syntax: Syntax, hunk: &Hunk) -> Spans {
    let held = |skip: LineKind| {
        let lines: Vec<&DiffLine> = hunk.lines.iter().filter(|line| line.kind != skip).collect();
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();

        lines
            .iter()
            .zip(spanning_text(syntax, &texts))
            .filter(|(line, _)| line.kind != LineKind::Context)
            .map(|(line, text)| (line.no, text))
            .collect()
    };

    Spans {
        old: held(LineKind::Added),
        new: held(LineKind::Removed),
    }
}

struct Placed {
    line: usize,
    token: Token,
    /// Whether space parts it from the token before it, which some languages read; `None` for the first.
    spaced: Option<bool>,
    /// Paired with a token that sits differently against its neighbour.
    respaced: bool,
    partner: Option<usize>,
}

type Lexed<'a> = Vec<(&'a DiffLine, Vec<Token>)>;

fn side(syntax: Syntax, hunk: &Hunk, skip: LineKind) -> Option<Lexed<'_>> {
    let lines: Vec<&DiffLine> = hunk.lines.iter().filter(|line| line.kind != skip).collect();
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    let tokens = lex(syntax, &texts)?;

    Some(lines.into_iter().zip(tokens).collect())
}

/// `true` where space parts a token from the one before.
fn spacing(text: &str, tokens: &[Token]) -> Vec<Option<bool>> {
    let mut rest = text;

    tokens
        .iter()
        .enumerate()
        .map(|(index, token)| {
            let at = rest.find(&token.text).unwrap_or(0);
            rest = rest
                .get(at.saturating_add(token.text.len())..)
                .unwrap_or("");

            (index > 0).then_some(at > 0)
        })
        .collect()
}

fn is_layout(token: &Token) -> bool {
    token.text.starts_with('⇥') || token.text == "␍"
}

/// Blocks are split at the context lines.
fn blocks(syntax: Syntax, lexed: Lexed<'_>) -> Vec<Vec<Placed>> {
    let mut blocks = vec![Vec::new()];

    for (line, mut tokens) in lexed {
        if line.kind == LineKind::Context {
            blocks.push(Vec::new());
            continue;
        }

        let mut spaces = spacing(&line.text, &tokens);

        if syntax.has(Feature::Indent) && !tokens.is_empty() {
            spaces.insert(0, None);
            tokens.insert(
                0,
                Token {
                    text: format!("⇥{}", indent_of(&line.text)),
                    kind: TokenKind::Delimiter,
                },
            );
        }

        if line.text.ends_with('\r') {
            spaces.push(None);
            tokens.push(Token {
                text: "␍".to_owned(),
                kind: TokenKind::Delimiter,
            });
        }

        if let Some(block) = blocks.last_mut() {
            block.extend(
                tokens
                    .into_iter()
                    .zip(spaces)
                    .map(|(token, spaced)| Placed {
                        line: line.no,
                        token,
                        spaced,
                        partner: None,
                        respaced: false,
                    }),
            );
        }
    }

    blocks
}

/// One row per old token and one past the end.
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

fn pair(old: &mut Placed, new: &mut Placed) {
    let respaced = old
        .spaced
        .zip(new.spaced)
        .is_some_and(|(before, after)| before != after);
    old.respaced = respaced;
    new.respaced = respaced;
    old.partner = Some(new.line);
    new.partner = Some(old.line);
}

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

#[derive(Clone, Copy, Default)]
struct Count {
    all: usize,
    code: usize,
    /// Code tokens that are not layout.
    words: usize,
}

fn counts(side: &[Placed]) -> HashMap<usize, Count> {
    let mut counts: HashMap<usize, Count> = HashMap::new();

    for placed in side {
        let count = counts.entry(placed.line).or_default();
        count.all = count.all.saturating_add(1);

        if placed.token.kind != TokenKind::Comment {
            count.code = count.code.saturating_add(1);

            if !is_layout(&placed.token) {
                count.words = count.words.saturating_add(1);
            }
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
    let Some(target) = tokens
        .next()
        .filter(|first| !first.respaced)
        .and_then(|first| first.partner)
    else {
        return false;
    };

    theirs(target) == mine
        && tokens.all(|placed| placed.partner == Some(target) && !placed.respaced)
}

fn record(
    side: &[Placed],
    other: &HashMap<usize, Count>,
    changed: &mut HashSet<usize>,
    comment: &mut HashSet<usize>,
    tokens: &mut HashMap<usize, Vec<Token>>,
) {
    let mine = counts(side);

    for line in side.chunk_by(|left, right| left.line == right.line) {
        let Some((no, count)) = line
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

        if one_line(line.iter(), count.all, |at| {
            other.get(&at).map_or(0, |found| found.all)
        }) {
            continue;
        }
        changed.insert(no);
        let same_code = count.words == 0
            || one_line(
                line.iter()
                    .filter(|placed| placed.token.kind != TokenKind::Comment),
                count.code,
                |at| other.get(&at).map_or(0, |found| found.code),
            );

        if same_code {
            comment.insert(no);
        }
    }
}

/// Whether a line opens a body the scanner does not follow, where a comment mark is content.
fn opens_unread_body(syntax: Syntax, line: &str) -> bool {
    let line = line.trim_end().trim_end_matches(['-', '+']);

    (syntax.has(Feature::Heredocs) && line.contains("<<"))
        || (syntax.has(Feature::BlockScalars) && line.ends_with(['|', '>']))
}

/// Whether a context line reads differently on the two sides, as when a change comments it out.
fn context_differs(old: &Lexed<'_>, new: &Lexed<'_>) -> bool {
    let context = |line: &&(&DiffLine, Vec<Token>)| line.0.kind == LineKind::Context;

    old.iter()
        .filter(context)
        .zip(new.iter().filter(context))
        .any(|(before, after)| before.1 != after.1)
}

/// Every changed line counts as a code change, so no noise rule that reads facts hides it.
fn all_changed(hunk: &Hunk) -> Facts {
    let mut facts = Facts::default();

    for line in &hunk.lines {
        match line.kind {
            LineKind::Removed => facts.old_changed.insert(line.no),
            LineKind::Added => facts.new_changed.insert(line.no),
            LineKind::Context => false,
        };
    }

    facts
}

pub(crate) fn facts_of(syntax: Syntax, hunk: &Hunk) -> Option<Facts> {
    if hunk
        .lines
        .iter()
        .any(|line| opens_unread_body(syntax, &line.text))
    {
        return Some(all_changed(hunk));
    }
    let (old, new) = (
        side(syntax, hunk, LineKind::Added)?,
        side(syntax, hunk, LineKind::Removed)?,
    );

    if context_differs(&old, &new) {
        return Some(all_changed(hunk));
    }
    let (old, new) = (blocks(syntax, old), blocks(syntax, new));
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
