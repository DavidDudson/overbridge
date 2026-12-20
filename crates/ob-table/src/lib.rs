//! The sort model of `src/table-sort.ts`: a view declares its columns and keeps a `SortState`; `sort_rows` orders the rows.

use std::cmp::Ordering;

/// How a column's values compare: numbers numerically, text by locale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Number,
    Text,
}

/// One value of a column.
#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Number(i64),
    /// A measure that is not a whole number; compares by `f64::total_cmp`.
    Float(f64),
    Text(String),
}

/// A sortable column. A row with no value sorts last in either direction.
#[derive(Debug)]
pub struct Column<T> {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// The first press sorts ascending although the values are numbers.
    pub starts_asc: bool,
    pub value: fn(&T) -> Option<Cell>,
}

impl<T> Clone for Column<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Column<T> {}

/// The sort in force; a view with none shows its default order and no marker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SortState {
    pub column: &'static str,
    pub desc: bool,
}

/// ICU root-collation order of the ASCII punctuation, which sorts before digits and letters.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// The unaccented letter a Latin-1 accented lowercase letter sorts as; any other character is its own base.
const fn base(letter: char) -> char {
    match letter {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        other => other,
    }
}

fn lower(letter: char) -> char {
    letter.to_lowercase().next().unwrap_or(letter)
}

/// Accent weight: none for a plain letter, else the accented letter itself, so a plain letter sorts first.
fn accent(letter: char) -> u32 {
    let folded = lower(letter);

    if base(folded) == folded {
        0
    } else {
        u32::from(folded)
    }
}

fn primary(letter: char) -> (u8, u32) {
    if letter.is_whitespace() {
        (0, u32::from(letter))
    } else if let Some(index) = PUNCTUATION.find(letter) {
        (1, u32::try_from(index).unwrap_or(u32::MAX))
    } else if letter.is_ascii_digit() {
        (2, u32::from(letter))
    } else {
        (3, u32::from(base(lower(letter))))
    }
}

/// `a.localeCompare(b)`: punctuation, then digits, then letters ignoring case, a lowercase letter before its capital.
///
/// Exact for ASCII and the Latin-1 letters (an accent only breaks a tie between equal base letters); other characters fall back to their lowercase code point.
pub fn locale_cmp(first: &str, second: &str) -> Ordering {
    first
        .chars()
        .map(primary)
        .cmp(second.chars().map(primary))
        .then_with(|| first.chars().map(accent).cmp(second.chars().map(accent)))
        .then_with(|| {
            first
                .chars()
                .zip(second.chars())
                .find(|(left, right)| left != right)
                .map_or(Ordering::Equal, |(left, right)| {
                    right.is_lowercase().cmp(&left.is_lowercase())
                })
        })
        .then_with(|| first.cmp(second))
}

const fn variant_rank(cell: &Cell) -> u8 {
    match cell {
        Cell::Number(_) => 0,
        Cell::Float(_) => 1,
        Cell::Text(_) => 2,
    }
}

fn compare(first: &Cell, second: &Cell) -> Ordering {
    match (first, second) {
        (Cell::Number(left), Cell::Number(right)) => left.cmp(right),
        (Cell::Float(left), Cell::Float(right)) => left.total_cmp(right),
        (Cell::Text(left), Cell::Text(right)) => locale_cmp(left, right),
        _ => variant_rank(first).cmp(&variant_rank(second)),
    }
}

const fn natural_desc<T>(column: &Column<T>) -> bool {
    matches!(column.kind, Kind::Number) && !column.starts_asc
}

fn order(desc: bool, first: Option<&Cell>, second: Option<&Cell>) -> Ordering {
    match (first, second) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Greater,
        (Some(_), None) => Ordering::Less,
        (Some(left), Some(right)) if desc => compare(right, left),
        (Some(left), Some(right)) => compare(left, right),
    }
}

/// `rows` ordered by `state`. `rows` is already in the view's default order and equal or missing values keep it, in both
/// directions. No state, or a column the view lacks, returns the default order.
#[must_use]
pub fn sort_rows<T: Clone>(rows: &[T], columns: &[Column<T>], state: Option<SortState>) -> Vec<T> {
    let Some((column, desc)) = state.and_then(|sort| {
        columns
            .iter()
            .find(|candidate| candidate.id == sort.column)
            .map(|found| (found, sort.desc))
    }) else {
        return rows.to_vec();
    };
    let mut keyed: Vec<(Option<Cell>, &T)> =
        rows.iter().map(|row| ((column.value)(row), row)).collect();

    keyed.sort_by(|(first, _), (second, _)| order(desc, first.as_ref(), second.as_ref()));

    keyed.into_iter().map(|(_, row)| row.clone()).collect()
}

const fn start_of<T>(column: &Column<T>) -> SortState {
    SortState {
        column: column.id,
        desc: natural_desc(column),
    }
}

/// The sort one column to the right (`forward`) or left, wrapping; from no sort, the first or last column.
#[must_use]
pub fn step_column<T>(
    state: Option<SortState>,
    columns: &[Column<T>],
    forward: bool,
) -> Option<SortState> {
    let last = columns.len().checked_sub(1)?;
    let at = state.and_then(|sort| columns.iter().position(|column| column.id == sort.column));
    let next = match (at, forward) {
        (None, true) => 0,
        (None | Some(0), false) => last,
        (Some(index), true) if index >= last => 0,
        (Some(index), true) => index.saturating_add(1),
        (Some(index), false) => index.saturating_sub(1),
    };

    columns.get(next).map(start_of)
}

/// The same column the other way round. From no sort, the first column's natural direction flipped.
#[must_use]
pub fn flip_direction<T>(state: Option<SortState>, columns: &[Column<T>]) -> Option<SortState> {
    state
        .map(|sort| SortState {
            desc: !sort.desc,
            ..sort
        })
        .or_else(|| {
            columns.first().map(|first| SortState {
                column: first.id,
                desc: !natural_desc(first),
            })
        })
}

/// The next of `presets` (column ids) after the current column, each in its natural direction; the first when the current is not one.
#[must_use]
pub fn cycle_preset<T>(
    state: Option<SortState>,
    columns: &[Column<T>],
    presets: &[&str],
) -> Option<SortState> {
    let at = state.and_then(|sort| presets.iter().position(|preset| *preset == sort.column));
    let next = at
        .map_or(0, |index| index.saturating_add(1))
        .checked_rem(presets.len())?;
    let id = presets.get(next)?;

    columns.iter().find(|column| column.id == *id).map(start_of)
}

const ASC_MARK: char = '▲';
const DESC_MARK: char = '▼';

/// A padded header cell with the sort marker put in its padding, so the columns keep their widths.
///
/// The marker goes after a left-aligned label and before a right-aligned one. `last` says the cell is the row's last column.
#[must_use]
pub fn mark_cell(
    cell: &str,
    label: &str,
    state: Option<SortState>,
    id: &str,
    last: bool,
) -> String {
    let Some(sort) = state.filter(|sort| sort.column == id) else {
        return cell.to_owned();
    };
    let mark = if sort.desc { DESC_MARK } else { ASC_MARK };
    let mut letters: Vec<char> = cell.chars().collect();
    let label_len = label.chars().count();
    let Some(at) = cell
        .split_once(label)
        .map(|(before, _)| before.chars().count())
    else {
        return cell.to_owned();
    };
    let after = at.saturating_add(label_len);

    let slot = if letters.len() > after {
        Some(after)
    } else if at > 0 {
        Some(at.saturating_sub(1))
    } else if last {
        letters.push(mark);
        None
    } else {
        letters.len().checked_sub(1)
    };

    if let Some(found) = slot.and_then(|index| letters.get_mut(index)) {
        *found = mark;
    }

    letters.into_iter().collect()
}

/// `by cpu ▼`, or "" with no sort. For a frame title.
#[must_use]
pub fn sort_title<T>(state: Option<SortState>, columns: &[Column<T>]) -> String {
    state
        .and_then(|sort| {
            columns
                .iter()
                .find(|column| column.id == sort.column)
                .map(|column| (column, sort.desc))
        })
        .map_or_else(String::new, |(column, desc)| {
            format!(
                "by {} {}",
                column.label,
                if desc { DESC_MARK } else { ASC_MARK }
            )
        })
}

/// The index of the row `key` names in `rows`, else `fallback` clamped into the list: the cursor stays on its row across a re-sort.
#[must_use]
pub fn keep_selected<T>(
    rows: &[T],
    key: Option<&str>,
    key_of: impl Fn(&T) -> String,
    fallback: usize,
) -> usize {
    key.and_then(|wanted| rows.iter().position(|row| key_of(row) == wanted))
        .unwrap_or_else(|| fallback.min(rows.len().saturating_sub(1)))
}
