//! The Tickets list's columns and sorts of `src/worklist-sort.ts`.

use ob_proto::gui::WorkStatus;
use ob_termtext::strip_control;

use crate::rank::Ranked;
use crate::table::{
    Cell, Column, Kind, SortState, cycle_preset, flip_direction, keep_selected, sort_rows,
    step_column,
};

const fn ready_order(item: &Ranked) -> i64 {
    if item.ready {
        0
    } else if matches!(item.row.status, WorkStatus::InProgress) {
        1
    } else {
        2
    }
}

/// The `ready` column's text: yes, wip or no.
#[must_use]
pub const fn ready_label(item: &Ranked) -> &'static str {
    match ready_order(item) {
        0 => "yes",
        1 => "wip",
        _ => "no",
    }
}

/// The epic column's text: the epic's title, else its key, else blank.
#[must_use]
pub fn epic_cell(item: &Ranked) -> String {
    let row = &item.row;
    let text = [row.epic_title.as_deref(), row.epic.as_deref()]
        .into_iter()
        .flatten()
        .find(|text| !text.is_empty())
        .unwrap_or_default();

    strip_control(text)
}

/// What keeps the cursor on a ticket across a re-sort: its link, else its key.
#[must_use]
pub fn row_key(item: &Ranked) -> String {
    if item.row.url.is_empty() {
        item.key.clone()
    } else {
        item.row.url.clone()
    }
}

/// Digit runs padded to twelve, so `ENG-999` sorts before `ENG-1000` as text.
fn natural_key(key: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();

    for letter in key.chars() {
        if letter.is_ascii_digit() {
            digits.push(letter);
            continue;
        }
        pad(&mut out, &mut digits);
        out.push(letter);
    }
    pad(&mut out, &mut digits);

    out
}

fn pad(out: &mut String, digits: &mut String) {
    for _fill in digits.chars().count()..12 {
        out.push('0');
    }
    out.push_str(digits);
    digits.clear();
}

fn number(value: usize) -> Cell {
    Cell::Number(i64::try_from(value).unwrap_or(i64::MAX))
}

fn epic_of(item: &Ranked) -> Option<Cell> {
    Some(epic_cell(item))
        .filter(|text| !text.is_empty())
        .map(Cell::Text)
}

/// The most class ranks the priority sort tells apart; a ticket with no class sorts after every class.
const MAX_CLASS_RANK: usize = 999;

fn priority_cell(item: &Ranked) -> Cell {
    let class = item
        .class_rank
        .map_or(MAX_CLASS_RANK, |rank| rank.min(MAX_CLASS_RANK));

    number(
        usize::from(item.prio)
            .saturating_mul(MAX_CLASS_RANK.saturating_add(1))
            .saturating_add(class),
    )
}

/// One per printed column, in screen order, so `<`/`>` step left and right.
pub const WORK_COLUMNS: [Column<Ranked>; 6] = [
    Column {
        id: "rank",
        label: "#",
        kind: Kind::Number,
        starts_asc: true,
        value: |item| Some(number(item.rank)),
    },
    Column {
        id: "ready",
        label: "ready",
        kind: Kind::Number,
        starts_asc: true,
        value: |item| Some(Cell::Number(ready_order(item))),
    },
    Column {
        id: "stream",
        label: "stream",
        kind: Kind::Number,
        starts_asc: true,
        value: |item| Some(number(item.stream)),
    },
    Column {
        id: "item",
        label: "item",
        kind: Kind::Text,
        starts_asc: false,
        value: |item| Some(Cell::Text(natural_key(&item.key))),
    },
    Column {
        id: "epic",
        label: "epic",
        kind: Kind::Text,
        starts_asc: false,
        value: epic_of,
    },
    Column {
        id: "title",
        label: "title",
        kind: Kind::Text,
        starts_asc: false,
        value: |item| Some(Cell::Text(item.row.title.clone())),
    },
];

/// Every sort the pane can be in: the printed columns and the priority sort, which `<`/`>` skip.
pub const SORT_COLUMNS: [Column<Ranked>; 7] = [
    WORK_COLUMNS[0],
    WORK_COLUMNS[1],
    WORK_COLUMNS[2],
    WORK_COLUMNS[3],
    WORK_COLUMNS[4],
    WORK_COLUMNS[5],
    Column {
        id: "priority",
        label: "priority",
        kind: Kind::Number,
        starts_asc: true,
        value: |item| Some(priority_cell(item)),
    },
];

/// A sort key of the Tickets list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    /// `s`: the next preset.
    Preset,
    /// `>`: the column to the right.
    Next,
    /// `<`: the column to the left.
    Prev,
    /// `S`: the other direction.
    Flip,
}

/// The presets `s` steps through; epic only when some ticket has one, so the first press always changes something.
fn presets_for(has_epic: bool) -> Vec<&'static str> {
    ["epic", "priority", "item"]
        .into_iter()
        .filter(|id| has_epic || *id != "epic")
        .collect()
}

/// The sort after `key`; after the last preset, `s` goes back to no sort.
#[must_use]
pub fn next_work_sort(state: Option<SortState>, key: SortKey, has_epic: bool) -> Option<SortState> {
    match key {
        SortKey::Next => step_column(state, &WORK_COLUMNS, true),
        SortKey::Prev => step_column(state, &WORK_COLUMNS, false),
        SortKey::Flip => flip_direction(state, &SORT_COLUMNS),
        SortKey::Preset => {
            let presets = presets_for(has_epic);
            let on_last = state.is_some_and(|sort| presets.last() == Some(&sort.column));

            if on_last {
                None
            } else {
                cycle_preset(state, &SORT_COLUMNS, &presets)
            }
        }
    }
}

/// The sort after a sort key, and the cursor's row in the list it gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resorted {
    pub sort: Option<SortState>,
    pub selected: usize,
}

/// A sort key pressed on `rows` (ranked and filtered, before the column sort): the next sort, and the cursor moved so it
/// stays on the ticket it was on.
#[must_use]
pub fn resort_tickets(
    rows: &[Ranked],
    sort: Option<SortState>,
    key: SortKey,
    selected: usize,
) -> Resorted {
    let chosen = sort_rows(rows, &SORT_COLUMNS, sort)
        .get(selected)
        .map(row_key);
    let next = next_work_sort(
        sort,
        key,
        rows.iter().any(|item| !epic_cell(item).is_empty()),
    );

    Resorted {
        sort: next,
        selected: keep_selected(
            &sort_rows(rows, &SORT_COLUMNS, next),
            chosen.as_deref(),
            row_key,
            selected,
        ),
    }
}
