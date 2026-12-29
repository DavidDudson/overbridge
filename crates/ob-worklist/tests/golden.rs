//! The model against golden results for the same rows.

use ob_proto::gui::WorkRow;
use ob_table::Cell;
use ob_termtext::Color;
use ob_worklist::{
    Class, Ranked, SORT_COLUMNS, SortKey, SortState, detail_lines, epic_cell, filter_ranked,
    keep_selected, mark_cell, next_work_sort, rank, ready_label, resort_tickets, row_key,
    sort_rows, sort_title, status_glyph, work_animated,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const GOLDEN: &str = include_str!("golden/model.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap_or_default()
}

fn list(value: &Value, name: &str) -> Vec<Value> {
    value[name].as_array().cloned().unwrap_or_default()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn rows() -> Vec<WorkRow> {
    serde_json::from_value(list(&golden(), "rows").into()).unwrap_or_default()
}

fn class_of(row: &WorkRow) -> Option<Class> {
    let has = |label: &str| row.labels.iter().any(|found| found == label);

    if has("class-a") {
        Some(Class {
            name: "A".to_owned(),
            rank: 0,
        })
    } else {
        has("class-b").then(|| Class {
            name: "B".to_owned(),
            rank: 1,
        })
    }
}

fn ranked() -> Vec<Ranked> {
    rank(&rows(), &class_of, &|_| 0)
}

#[test]
fn work_closer_to_shipping_goes_first_within_a_class() {
    let by = |class: fn(&str) -> usize| {
        let pair: Vec<_> = rows().into_iter().take(2).collect();
        let second = pair[1].id.clone();
        let ranked = rank(
            &pair,
            &|found| {
                Some(Class {
                    name: "A".to_owned(),
                    rank: class(&found.id),
                })
            },
            &|found| if found.id == second { 2 } else { 6 },
        );
        (
            ranked[0].row.id == second,
            ranked[0].ready == ranked[1].ready,
        )
    };

    assert_eq!(by(|_| 0), (true, true));
}

fn keys(items: &[Ranked]) -> Vec<String> {
    items.iter().map(|item| item.key.clone()).collect()
}

fn names(values: &[Value]) -> Vec<String> {
    values.iter().map(text).collect()
}

fn state_of(value: &Value) -> Option<SortState> {
    let column = value["column"].as_str()?;
    let found = SORT_COLUMNS
        .iter()
        .find(|candidate| candidate.id == column)?;

    Some(SortState {
        column: found.id,
        desc: value["desc"].as_bool().unwrap_or_default(),
    })
}

fn state_json(state: Option<SortState>) -> Value {
    state.map_or(
        Value::Null,
        |sort| json!({ "column": sort.column, "desc": sort.desc }),
    )
}

fn key_of_action(name: &str) -> Option<SortKey> {
    match name {
        "sort" => Some(SortKey::Preset),
        "sort-next" => Some(SortKey::Next),
        "sort-prev" => Some(SortKey::Prev),
        "sort-dir" => Some(SortKey::Flip),
        _ => None,
    }
}

#[test]
fn ranking_matches() {
    let got: Vec<Value> = ranked()
        .iter()
        .map(|item| json!({ "key": item.key, "rank": item.rank, "ready": item.ready, "stream": item.stream, "reasons": item.reasons, "prio": item.prio, "classRank": item.class_rank }))
        .collect();

    assert_eq!(got, list(&golden(), "ranked"));
}

#[test]
fn filters_match() {
    let all = ranked();

    for case in list(&golden(), "filters") {
        assert_eq!(
            keys(&filter_ranked(&all, &text(&case["query"]))),
            names(&list(&case, "keys")),
            "query {}",
            case["query"]
        );
    }
}

#[test]
fn details_match() {
    let all = ranked();

    for case in list(&golden(), "details") {
        let Some(item) = all.iter().find(|found| found.key == text(&case["key"])) else {
            continue;
        };

        assert_eq!(
            detail_lines(item, &all),
            names(&list(&case, "lines")),
            "item {}",
            item.key
        );
    }
}

#[test]
fn sort_keys_match() {
    let all = ranked();
    let mut state = None;
    let mut selected = 0;

    for case in list(&golden(), "sorts") {
        let action = text(&case["action"]);
        let Some(key) = key_of_action(&action) else {
            continue;
        };
        let moved = resort_tickets(&all, state, key, selected);
        state = moved.sort;
        selected = moved.selected;

        assert_eq!(state_json(state), case["sort"], "after {action}");
        assert_eq!(
            selected,
            case["selected"]
                .as_u64()
                .map_or(0, |index| usize::try_from(index).unwrap_or(0)),
            "cursor after {action}"
        );
        assert_eq!(
            keys(&sort_rows(&all, &SORT_COLUMNS, state)),
            names(&list(&case, "order")),
            "order after {action}"
        );
    }
}

#[test]
fn the_epic_preset_is_skipped_without_epics() {
    let bare: Vec<Ranked> = ranked()
        .into_iter()
        .filter(|item| item.row.epic.is_none())
        .collect();
    let mut state = None;
    let mut got = Vec::new();

    for _press in 0..5 {
        state = resort_tickets(&bare, state, SortKey::Preset, 0).sort;
        got.push(state_json(state));
    }

    assert_eq!(got, list(&golden(), "noEpicSorts"));
    assert_eq!(
        state_json(next_work_sort(None, SortKey::Preset, false)),
        golden()["nextEmptyEpic"]
    );
}

#[test]
fn header_marks_and_titles_match() {
    for case in list(&golden(), "marks") {
        let got = mark_cell(
            &text(&case["cell"]),
            &text(&case["label"]),
            state_of(&case["sort"]),
            &text(&case["id"]),
            case["last"].as_bool().unwrap_or_default(),
        );

        assert_eq!(got, text(&case["out"]), "{case}");
    }

    for case in list(&golden(), "titles") {
        assert_eq!(
            sort_title(state_of(&case["sort"]), &SORT_COLUMNS),
            text(&case["title"])
        );
    }
}

#[test]
fn the_cursor_stays_on_its_row() {
    for case in list(&golden(), "keeps") {
        let rows = names(&list(&case, "keys"));
        let at = keep_selected(
            &rows,
            case["key"].as_str(),
            Clone::clone,
            usize::try_from(case["fallback"].as_u64().unwrap_or(0)).unwrap_or(0),
        );

        assert_eq!(
            at,
            usize::try_from(case["at"].as_u64().unwrap_or(0)).unwrap_or(0),
            "{case}"
        );
    }
}

#[test]
fn cells_and_looks_match() {
    for case in list(&golden(), "ready") {
        let all = ranked();
        let Some(item) = all.iter().find(|found| found.key == text(&case["key"])) else {
            continue;
        };

        assert_eq!(
            (ready_label(item), epic_cell(item), row_key(item)),
            (
                case["label"].as_str().unwrap_or_default(),
                text(&case["epic"]),
                text(&case["rowKey"])
            )
        );
    }

    let all = ranked();
    let moving = ranked()
        .into_iter()
        .find(|item| item.row.status.as_str() == "in-progress");

    assert_eq!(work_animated(&all), golden()["animated"][0]);
    assert_eq!(work_animated(&[]), golden()["animated"][1]);
    assert_eq!(
        moving.map(|item| (
            status_glyph(&item, 0).icon,
            status_glyph(&item, 130).icon,
            status_glyph(&item, 0).color
        )),
        Some(("⠋", "⠙", Color::Yellow))
    );
}

#[test]
fn the_priority_column_keeps_class_order_inside_an_armada() {
    let row = rows().swap_remove(0);
    let pair = [
        WorkRow {
            id: "a".to_owned(),
            ..row.clone()
        },
        WorkRow {
            id: "b".to_owned(),
            ..row
        },
    ];
    let ranked = rank(
        &pair,
        &|found| {
            Some(Class {
                name: "A".to_owned(),
                rank: if found.id == "a" { 1000 } else { 1002 },
            })
        },
        &|_| 0,
    );
    let cells: Vec<_> = SORT_COLUMNS
        .iter()
        .filter(|column| column.id == "priority")
        .flat_map(|column| ranked.iter().filter_map(column.value))
        .collect();

    assert!(
        matches!(cells[..], [Cell::Number(first), Cell::Number(second)] if first < second),
        "{cells:?}"
    );
}
