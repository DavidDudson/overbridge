//! Work's Kanban view: the shown tickets in a column per tracker status. Read-only.

use std::collections::BTreeMap;

use ob_gui_api::Token;
use ob_proto::gui::{WorkRow, WorkStatus, Worklist};

use crate::lines::{Span, ViewLine};
use crate::work_graph::priority_span;
use crate::work_people::{owner_span, pr_span};
use crate::worklist::{Row, blocked, row_key};

const NO_STATUS: &str = "No status";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanbanCard {
    /// The card's place in the shown order, which selects it.
    pub index: usize,
    /// Names the ticket across reads, where `index` does not.
    pub key: String,
    pub id: String,
    pub repo: String,
    pub title: String,
    pub priority: Option<Span>,
    pub facts: Vec<Span>,
    pub selected: bool,
    /// Whether there is a page to open and a notification to silence.
    pub linked: bool,
    pub silenced: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KanbanColumn {
    /// The tracker's status, which tells apart columns that share a title.
    pub state: Option<String>,
    pub title: String,
    pub cards: Vec<KanbanCard>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KanbanBoard {
    pub columns: Vec<KanbanColumn>,
    pub above: Vec<ViewLine>,
    pub below: Vec<ViewLine>,
}

/// The repo and the link or id, so that tickets sharing either stay apart.
pub(crate) fn card_key(work: &WorkRow) -> String {
    format!("{}|{}", work.repo, row_key(work))
}

fn column_of(work: &WorkRow) -> String {
    work.state.as_deref().unwrap_or_default().to_lowercase()
}

const fn stage(status: WorkStatus) -> u8 {
    match status {
        WorkStatus::Todo | WorkStatus::Unknown => 0,
        WorkStatus::Blocked => 1,
        WorkStatus::InProgress => 2,
        WorkStatus::Done => 3,
    }
}

/// Puts each column's rows together, keeping their order within it. Columns go from the least
/// to the most advanced of all listed rows, so filtering never moves one; no status comes first.
pub(crate) fn ordered<'model>(list: &Worklist, mut rows: Vec<Row<'model>>) -> Vec<Row<'model>> {
    let stages = list.rows.iter().fold(BTreeMap::new(), |mut stages, work| {
        let at = stages.entry(column_of(work)).or_insert(u8::MAX);
        *at = stage(work.status).min(*at);

        stages
    });
    rows.sort_by_cached_key(|row| {
        let name = column_of(row.work);

        (row.work.state.is_some(), stages.get(&name).copied(), name)
    });

    rows
}

fn card(index: usize, work: &WorkRow, selected: bool) -> KanbanCard {
    KanbanCard {
        index,
        key: card_key(work),
        id: work.id.clone(),
        repo: work.repo.clone(),
        title: work.title.clone(),
        priority: priority_span(work),
        facts: [owner_span(work), pr_span(work)]
            .into_iter()
            .filter(|span| !span.text.is_empty())
            .chain(blocked(work).then(|| Span::new("Blocked", Token::StatusAttention)))
            .collect(),
        selected,
        linked: !work.url.is_empty(),
        silenced: work
            .ranking
            .as_ref()
            .is_some_and(|ranking| ranking.silenced),
    }
}

/// `rows` as [`ordered`] left them.
pub(crate) fn columns(rows: &[Row<'_>], cursor: usize) -> Vec<KanbanColumn> {
    let mut start = 0_usize;

    rows.chunk_by(|left, right| {
        left.work.state.is_some() == right.work.state.is_some()
            && column_of(left.work) == column_of(right.work)
    })
    .map(|chunk| {
        let first = start;
        start = start.saturating_add(chunk.len());

        let state = chunk.first().and_then(|row| row.work.state.clone());

        KanbanColumn {
            title: state.clone().unwrap_or_else(|| NO_STATUS.to_owned()),
            state,
            cards: (first..)
                .zip(chunk)
                .map(|(index, row)| card(index, row.work, index == cursor))
                .collect(),
        }
    })
    .collect()
}

/// The card `by` columns from `cursor`, as far down as it was, or the column's last.
pub(crate) fn across(rows: &[Row<'_>], cursor: usize, by: isize) -> usize {
    let columns = columns(rows, cursor);
    let Some((column, depth)) = columns.iter().enumerate().find_map(|(at, column)| {
        let depth = column.cards.iter().position(|card| card.selected)?;

        Some((at, depth))
    }) else {
        return cursor;
    };

    columns
        .get(column.saturating_add_signed(by))
        .and_then(|next| next.cards.get(depth).or_else(|| next.cards.last()))
        .map_or(cursor, |card| card.index)
}
