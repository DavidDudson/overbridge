use ob_gui_api::Token;
use ob_proto::gui::{WorkStatus, Worklist};
use ob_worklist::{
    Cell, Column, Kind, SortState, age, cycle_preset, flip_direction, row_priority, sort_rows,
    step_column,
};

use crate::lines::{Mark, Span, ViewLine};
use crate::work_decor;
use crate::work_groups::GroupHead;
use crate::work_people;
use crate::worklist::{Ready, Row, epic_text, has_epic, natural_key};

pub(crate) const LOWEST_PRIORITY: u8 = 3;
const FIELD_WEIGHT: u8 = 8;
const TITLE: &str = "title";

pub(crate) const DEFAULT_SORT: SortState = SortState {
    column: "rank",
    desc: false,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableHead {
    pub id: &'static str,
    pub label: String,
    pub weight: u8,
    pub sorted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkLine {
    pub line: ViewLine,
    pub badges: Vec<Span>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkTable {
    pub above: Vec<ViewLine>,
    pub heads: Vec<TableHead>,
    pub rows: Vec<WorkLine>,
    pub groups: Vec<GroupHead>,
    pub below: Vec<ViewLine>,
}

struct TicketColumn<'model> {
    weight: u8,
    sort: Column<Row<'model>>,
    cell: fn(&Row<'model>, &Seen<'_>) -> Span,
}

struct Seen<'a> {
    now_ms: i64,
    viewers: &'a [String],
}

fn number(value: usize) -> Cell {
    Cell::Number(i64::try_from(value).unwrap_or(i64::MAX))
}

/// In progress before the rest, each by the server's rank, which alone puts ready tickets first.
fn started_then_rank(row: &Row<'_>) -> Option<Cell> {
    const AFTER_STARTED: i64 = 1 << 32;

    let rank = row
        .work
        .ranking
        .as_ref()
        .and_then(|ranking| i64::try_from(ranking.rank).ok());

    match row.ready {
        Ready::Wip => Some(rank.unwrap_or(0)),
        Ready::Yes | Ready::No => rank.map(|rank| AFTER_STARTED.saturating_add(rank)),
    }
    .map(Cell::Number)
}

fn text(value: &str) -> Option<Cell> {
    (!value.is_empty()).then(|| Cell::Text(value.to_owned()))
}

fn priority(row: &Row<'_>) -> Option<u8> {
    Some(row_priority(row.work)).filter(|value| *value <= LOWEST_PRIORITY)
}

fn stream(row: &Row<'_>) -> Option<usize> {
    row.work.ranking.as_ref().map(|ranking| ranking.stream)
}

fn timestamp_order(iso: &str) -> Option<Cell> {
    ob_worklist::epoch_ms(iso).map(Cell::Number)
}

pub(crate) fn status_span(row: &Row<'_>) -> Span {
    let (word, token) = match (row.ready, &row.work.status) {
        (Ready::Yes, _) => ("Can start", Token::StatusDone),
        (Ready::Wip, _) => ("Working", Token::StatusRunning),
        (Ready::No, WorkStatus::Done) => ("Done", Token::InkMuted),
        (Ready::No, WorkStatus::Todo | WorkStatus::Blocked) => ("Blocked", Token::InkMuted),
        (Ready::No, _) => ("Unknown", Token::InkMuted),
    };

    Span::new(word, token)
}

fn ticket_span(row: &Row<'_>) -> Span {
    let mut span = Span::new(row.work.id.as_str(), Token::InkBright);
    if row.work.ranking.as_ref().is_some_and(|rank| rank.silenced) {
        span.mark = Some(Mark::Silenced);
    }

    span
}

fn columns<'model>() -> Vec<TicketColumn<'model>> {
    ticket_columns()
        .into_iter()
        .chain(people_columns())
        .chain([updated_column()])
        .collect()
}

fn ticket_columns<'model>() -> [TicketColumn<'model>; 6] {
    [
        TicketColumn {
            weight: 12,
            sort: Column {
                id: "rank",
                label: "Status",
                kind: Kind::Number,
                starts_asc: true,
                value: started_then_rank,
            },
            cell: |row, _| status_span(row),
        },
        TicketColumn {
            weight: 9,
            sort: Column {
                id: "priority",
                label: "Priority",
                kind: Kind::Number,
                starts_asc: true,
                value: |row| priority(row).map(|value| Cell::Number(i64::from(value))),
            },
            cell: |row, _| {
                let value = priority(row).map_or_else(String::new, |value| format!("P{value}"));

                Span::new(value, Token::Ink)
            },
        },
        TicketColumn {
            weight: 9,
            sort: Column {
                id: "stream",
                label: "Stream",
                kind: Kind::Number,
                starts_asc: true,
                value: |row| stream(row).map(number),
            },
            cell: |row, _| {
                let value = stream(row).map_or_else(String::new, |value| format!("s{value}"));

                Span::new(value, Token::InkMuted)
            },
        },
        TicketColumn {
            weight: 9,
            sort: Column {
                id: "item",
                label: "Ticket",
                kind: Kind::Text,
                starts_asc: true,
                value: |row| Some(Cell::Text(natural_key(&row.work.id))),
            },
            cell: |row, _| ticket_span(row),
        },
        TicketColumn {
            weight: 33,
            sort: Column {
                id: TITLE,
                label: "Title",
                kind: Kind::Text,
                starts_asc: true,
                value: |row| text(&row.work.title),
            },
            cell: |row, _| Span::new(row.work.title.as_str(), Token::Ink),
        },
        TicketColumn {
            weight: 19,
            sort: Column {
                id: "epic",
                label: "Epic",
                kind: Kind::Text,
                starts_asc: true,
                value: |row| text(epic_text(row.work)),
            },
            cell: |row, _| Span::new(epic_text(row.work), Token::InkMuted),
        },
    ]
}

fn people_columns<'model>() -> [TicketColumn<'model>; 4] {
    [
        TicketColumn {
            weight: 10,
            sort: Column {
                id: "owner",
                label: "Owner",
                kind: Kind::Text,
                starts_asc: true,
                value: |row| row.work.owner.as_deref().and_then(text),
            },
            cell: |row, _| work_people::owner_span(row.work),
        },
        TicketColumn {
            weight: 14,
            sort: Column {
                id: "pr",
                label: "PR",
                kind: Kind::Number,
                starts_asc: true,
                value: |row| {
                    row.work
                        .pr
                        .as_ref()
                        .and_then(|pr| i64::try_from(pr.number).ok())
                        .map(Cell::Number)
                },
            },
            cell: |row, _| work_people::pr_span(row.work),
        },
        TicketColumn {
            weight: 22,
            sort: Column {
                id: "reviewer",
                label: "Reviewer",
                kind: Kind::Text,
                starts_asc: true,
                value: |row| {
                    let lead = work_people::lead_reviewer(row.work, row.viewers)?;

                    text(work_people::name_of(row.viewers, &lead.login))
                },
            },
            cell: |row, seen| work_people::reviewer_span(row.work, seen.viewers),
        },
        TicketColumn {
            weight: 6,
            sort: Column {
                id: "frees",
                label: "Frees",
                kind: Kind::Number,
                starts_asc: false,
                value: |row| {
                    Some(work_people::frees_total(row.work))
                        .filter(|total| *total > 0)
                        .map(number)
                },
            },
            cell: |row, _| work_people::frees_span(row.work),
        },
    ]
}

fn updated_column<'model>() -> TicketColumn<'model> {
    TicketColumn {
        weight: 9,
        sort: Column {
            id: "updated",
            label: "Updated",
            kind: Kind::Number,
            starts_asc: false,
            value: |row| timestamp_order(&row.work.updated_at),
        },
        cell: |row, seen| Span::new(age(&row.work.updated_at, seen.now_ms), Token::InkMuted),
    }
}

fn visible<'model>(list: &Worklist) -> Vec<TicketColumn<'model>> {
    let epic = has_epic(list);

    columns()
        .into_iter()
        .filter(|column| epic || column.sort.id != "epic")
        .collect()
}

fn sorts<'model>(list: &Worklist) -> Vec<Column<Row<'model>>> {
    visible(list)
        .into_iter()
        .map(|column| column.sort)
        .collect()
}

pub(crate) fn sorted<'model>(
    list: &Worklist,
    rows: &[Row<'model>],
    sort: SortState,
) -> Vec<Row<'model>> {
    sort_rows(rows, &sorts(list), Some(sort))
}

pub(crate) const SORT_KEYS: [&str; 6] = ["s", "S", "<", ">", "[", "]"];

pub(crate) fn key_sort(list: &Worklist, sort: SortState, key: &str) -> SortState {
    let columns = sorts(list);
    let next = match key {
        ">" | "]" => step_column(Some(sort), &columns, true),
        "<" | "[" => step_column(Some(sort), &columns, false),
        "S" => flip_direction(Some(sort), &columns),
        _preset => {
            let presets: Vec<_> = ["epic", "priority", "item"]
                .into_iter()
                .filter(|id| columns.iter().any(|column| column.id == *id))
                .collect();
            if presets.last() == Some(&sort.column) {
                None
            } else {
                cycle_preset(Some(sort), &columns, &presets)
            }
        }
    };

    next.unwrap_or(DEFAULT_SORT)
}

pub(crate) fn head_sort(list: &Worklist, sort: SortState, id: &str) -> SortState {
    sorts(list)
        .into_iter()
        .find(|column| column.id == id)
        .map_or(sort, |column| SortState {
            column: column.id,
            desc: if sort.column == column.id {
                !sort.desc
            } else {
                matches!(column.kind, Kind::Number) && !column.starts_asc
            },
        })
}

pub(crate) fn heads(list: &Worklist, sort: SortState) -> Vec<TableHead> {
    let mut heads = Vec::new();

    for column in visible(list) {
        if column.sort.id == TITLE {
            heads.extend(list.columns.iter().map(|name| TableHead {
                id: "",
                label: name.clone(),
                weight: FIELD_WEIGHT,
                sorted: None,
            }));
        }
        heads.push(TableHead {
            id: column.sort.id,
            label: column.sort.label.to_owned(),
            weight: column.weight,
            sorted: (sort.column == column.sort.id).then_some(sort.desc),
        });
    }

    heads
}

pub(crate) fn cells(list: &Worklist, row: &Row<'_>, now_ms: i64) -> ViewLine {
    let silenced = row.work.ranking.as_ref().is_some_and(|rank| rank.silenced);
    let mut spans = Vec::new();
    let seen = Seen {
        now_ms,
        viewers: &list.viewers,
    };

    for column in visible(list) {
        if column.sort.id == TITLE {
            spans.extend(
                list.columns
                    .iter()
                    .map(|name| work_decor::field(row.work, name)),
            );
        }
        spans.push((column.cell)(row, &seen));
    }
    if silenced {
        for span in &mut spans {
            span.token = Token::InkMuted;
        }
    }

    ViewLine {
        spans,
        selected: false,
    }
}

pub(crate) fn badges(row: &Row<'_>) -> Vec<Span> {
    let silenced = row.work.ranking.as_ref().is_some_and(|rank| rank.silenced);
    let mut spans = work_decor::badges(row.work);

    if silenced {
        for span in &mut spans {
            span.token = Token::InkMuted;
        }
    }

    spans
}
