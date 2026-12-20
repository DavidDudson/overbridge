//! How a list is ordered (`src/sort-mode.ts`): every mode ends in the name, so the order never changes between two draws.

use std::cmp::Ordering;

use crate::row::PrRow;
use crate::time::parse_iso_ms;

/// The orderings a list cycles through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortMode {
    Alpha,
    /// What needs doing first.
    #[default]
    Status,
    Age,
}

impl SortMode {
    /// What the mode is called on screen.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Alpha => "a-z",
            Self::Status => "by status",
            Self::Age => "by age",
        }
    }

    /// The mode after this one, wrapping.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Alpha => Self::Status,
            Self::Status => Self::Age,
            Self::Age => Self::Alpha,
        }
    }
}

/// What a PR needs, worst first: the rank of `HEALTH_LOOK` in `src/pr-look.ts`.
fn health_rank(row: &PrRow) -> u8 {
    let decision = row.decision.as_deref();

    if row.mergeable.as_deref() == Some("CONFLICTING") {
        0
    } else if decision == Some("CHANGES_REQUESTED") {
        1
    } else if row.ci.as_deref() == Some("failure") {
        2
    } else if row.draft {
        4
    } else if row.ci.as_deref() == Some("pending") || decision == Some("REVIEW_REQUIRED") {
        3
    } else {
        5
    }
}

/// Weight of one non-digit character: the punctuation of a `repo#number` name sorts before digits, digits before letters, and
/// letters ignore case.
fn primary(letter: char) -> u32 {
    match letter {
        '_' => 0,
        '-' => 1,
        '.' => 2,
        '/' => 3,
        '#' => 4,
        '0'..='9' => 5,
        _ if letter.is_ascii_alphabetic() => {
            6_u32.saturating_add(u32::from(letter.to_ascii_lowercase()).saturating_sub(97))
        }
        _ => 100_u32.saturating_add(u32::from(letter)),
    }
}

fn run_of(text: &[char]) -> usize {
    text.iter()
        .position(|letter| !letter.is_ascii_digit())
        .unwrap_or(text.len())
}

fn value(run: &[char]) -> &[char] {
    let start = run
        .iter()
        .position(|digit| *digit != '0')
        .unwrap_or(run.len());

    run.get(start..).unwrap_or_default()
}

/// The digit runs at the head of both texts: their lengths and how their values order.
fn numbers(ours: &[char], theirs: &[char]) -> (usize, usize, Ordering) {
    let (ours_len, theirs_len) = (run_of(ours), run_of(theirs));
    let (ours_value, theirs_value) = (
        value(ours.get(..ours_len).unwrap_or_default()),
        value(theirs.get(..theirs_len).unwrap_or_default()),
    );

    (
        ours_len,
        theirs_len,
        ours_value
            .len()
            .cmp(&theirs_value.len())
            .then_with(|| ours_value.cmp(theirs_value)),
    )
}

/// How two letters of the same weight order: the lower case one first; equal for any other pair.
fn case_of(mine: char, other: char) -> Ordering {
    if mine == other || primary(mine) != primary(other) {
        Ordering::Equal
    } else if mine.is_ascii_lowercase() {
        Ordering::Less
    } else {
        Ordering::Greater
    }
}

/// `naturalSort` (`localeCompare` with numeric collation) for the names a PR list holds: numbers go by value, characters by
/// primary weight, and the first case difference decides a tie, lower case first.
#[must_use]
pub fn natural_cmp(left: &str, right: &str) -> Ordering {
    let (first, second): (Vec<char>, Vec<char>) = (left.chars().collect(), right.chars().collect());
    let (mut ours, mut theirs) = (first.as_slice(), second.as_slice());
    let mut case = Ordering::Equal;

    while let (Some(&mine), Some(&other)) = (ours.first(), theirs.first()) {
        let (take_ours, take_theirs, order) = if mine.is_ascii_digit() && other.is_ascii_digit() {
            numbers(ours, theirs)
        } else {
            if case == Ordering::Equal {
                case = case_of(mine, other);
            }

            (1, 1, primary(mine).cmp(&primary(other)))
        };

        if order != Ordering::Equal {
            return order;
        }

        ours = ours.get(take_ours..).unwrap_or_default();
        theirs = theirs.get(take_theirs..).unwrap_or_default();
    }

    ours.len().cmp(&theirs.len()).then(case)
}

/// The PR rows ordered by `mode`: repo and number, how much each needs (conflicts first), or the longest-waiting first. Ties
/// fall back to the name, so a refresh never reshuffles.
#[must_use]
pub fn sort_pr_rows(rows: &[PrRow], mode: SortMode) -> Vec<PrRow> {
    let name = |row: &PrRow| format!("{}#{}", row.repo, row.number);
    let since = |row: &PrRow| parse_iso_ms(&row.updated_at);
    let mut out = rows.to_vec();

    out.sort_by(|left, right| {
        let by_name = || natural_cmp(&name(left), &name(right));

        match mode {
            SortMode::Alpha => by_name(),
            SortMode::Status => health_rank(left)
                .cmp(&health_rank(right))
                .then_with(by_name),
            SortMode::Age => match (since(left), since(right)) {
                (Some(old), Some(new)) => old.cmp(&new),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            }
            .then_with(by_name),
        }
    });

    out
}
