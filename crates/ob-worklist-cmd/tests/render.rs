//! The list and detail rows against what `src/worklist-run.ts` drew for the same tickets (recorded with the model's rows).

use std::collections::HashSet;

use ob_decor::{Badge, ListDecor, RowDecor};
use ob_proto::gui::WorkRow;
use ob_termtext::Color;
use ob_worklist::{Class, Ranked, SORT_COLUMNS, SortState, filter_ranked, rank, sort_rows};
use ob_worklist_cmd::{ListView, render_detail, render_list};
use pretty_assertions::assert_eq;
use serde_json::Value;

const MODEL: &str = include_str!("../../ob-worklist/tests/golden/model.json");
const RENDER: &str = include_str!("golden/render.json");

static NULL: Value = Value::Null;

trait At {
    fn at(&self, key: &str) -> &Value;
}

impl At for Value {
    fn at(&self, key: &str) -> &Value {
        self.get(key).unwrap_or(&NULL)
    }
}

fn json(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or_default()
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

fn everything() -> Vec<Ranked> {
    let rows: Vec<WorkRow> =
        serde_json::from_value(json(MODEL).at("rows").clone()).unwrap_or_default();

    rank(&rows, &class_of)
}

fn lines(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row.as_str().map(str::to_owned))
        .collect()
}

fn count(value: &Value) -> usize {
    value
        .as_u64()
        .and_then(|found| usize::try_from(found).ok())
        .unwrap_or_default()
}

fn sort_of(value: &Value) -> Option<SortState> {
    let column = value.at("column").as_str()?;
    let found = SORT_COLUMNS
        .iter()
        .find(|candidate| candidate.id == column)?;

    Some(SortState {
        column: found.id,
        desc: value.at("desc").as_bool().unwrap_or_default(),
    })
}

/// The decorators' rows and columns a case was drawn with; none when it had none.
fn decor_of(value: &Value) -> Option<ListDecor> {
    let columns = value.get("columns")?;
    let rows = value.get("rows")?.as_object()?;

    Some(ListDecor {
        columns: texts(columns),
        rows: rows
            .iter()
            .map(|(key, row)| {
                let badges = row
                    .at("badges")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|badge| Badge {
                        text: badge.at("text").as_str().unwrap_or_default().to_owned(),
                        color: badge.at("color").as_str().and_then(Color::from_name),
                    })
                    .collect();
                let fields = row
                    .at("fields")
                    .as_object()
                    .into_iter()
                    .flatten()
                    .map(|(name, text)| {
                        (name.clone(), text.as_str().unwrap_or_default().to_owned())
                    })
                    .collect();

                (key.clone(), RowDecor { badges, fields })
            })
            .collect(),
    })
}

fn texts(value: &Value) -> Vec<String> {
    lines(value)
}

#[test]
fn list_rows_match_the_ts() {
    let all = everything();

    for case in json(RENDER)
        .at("cases")
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let name = case.at("name").as_str().unwrap_or_default();
        let filter = case.at("filter").as_str().unwrap_or_default();
        let sort = sort_of(case.at("sort"));
        let narrowed: Vec<Ranked> = if filter.is_empty() {
            all.clone()
        } else {
            all.iter()
                .filter(|item| item.key.contains(filter))
                .cloned()
                .collect()
        };
        let list = sort_rows(&narrowed, &SORT_COLUMNS, sort);
        let opts = case.at("opts");
        let silenced: HashSet<String> = texts(case.at("silenced")).into_iter().collect();
        let notes = texts(opts.at("notes"));
        let decor = decor_of(case.at("decor"));
        let view = ListView {
            selected: count(opts.at("selected")),
            offset: count(opts.at("offset")),
            height: count(opts.at("height")),
            width: count(opts.at("width")),
            message: opts.at("message").as_str().unwrap_or_default(),
            notes: &notes,
            filter,
            now_ms: opts.at("now").as_i64().unwrap_or_default(),
            silenced: &silenced,
            bound: opts.at("bound").as_str().unwrap_or_default(),
            sort,
            decor: decor.as_ref(),
        };

        assert_eq!(render_list(&list, &view), lines(case.at("rows")), "{name}");
    }
}

#[test]
fn detail_rows_match_the_ts() {
    let all = everything();

    for case in json(RENDER)
        .at("details")
        .as_array()
        .cloned()
        .unwrap_or_default()
    {
        let key = case.at("key").as_str().unwrap_or_default();
        let Some(item) = all.iter().find(|found| found.key == key) else {
            continue;
        };
        let rows = render_detail(
            item,
            &all,
            count(case.at("height")),
            count(case.at("width")),
            case.at("message").as_str().unwrap_or_default(),
        );

        assert_eq!(rows, lines(case.at("rows")), "{key}");
    }
}

#[test]
fn a_filter_matching_nothing_says_so() {
    let none = filter_ranked(&everything(), "zzz");

    assert_eq!(none.len(), 0);
}
