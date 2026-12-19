//! The model against what the TypeScript produced for the same input (recorded from `src/decorators.ts` and `src/decor-lists.ts`).

use ob_decor::{
    Badge, Record, Started, field_cells, field_columns, field_header, fit_with_badges, list_decor,
    painted_tail, parse_record, plain_cell, run_due, title_cell,
};
use ob_termtext::Color;
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const GOLDEN: &str = include_str!("golden/model.json");

fn golden() -> Value {
    serde_json::from_str(GOLDEN).unwrap_or_default()
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    value.get(name).unwrap_or(&Value::Null)
}

fn nth(value: &Value, at: usize) -> &Value {
    value.get(at).unwrap_or(&Value::Null)
}

fn names_of(value: &Value) -> Vec<String> {
    list(value)
        .iter()
        .filter_map(|name| name.as_str().map(str::to_owned))
        .collect()
}

fn list(value: &Value) -> Vec<Value> {
    value.as_array().cloned().unwrap_or_default()
}

const fn color_name(color: Color) -> &'static str {
    match color {
        Color::Red => "red",
        Color::Green => "green",
        Color::Yellow => "yellow",
        Color::Blue => "blue",
        Color::Purple => "purple",
        Color::Cyan => "cyan",
        Color::Grey => "grey",
    }
}

fn badge_json(badge: &Badge) -> Value {
    badge.color.map_or_else(
        || json!({ "text": badge.text }),
        |color| json!({ "text": badge.text, "color": color_name(color) }),
    )
}

fn badges_of(value: &Value) -> Vec<Badge> {
    list(value)
        .iter()
        .map(|badge| Badge {
            text: badge["text"].as_str().unwrap_or_default().to_owned(),
            color: badge["color"].as_str().and_then(Color::from_name),
        })
        .collect()
}

fn fields_json(fields: &[(String, String)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(name, text)| (name.clone(), json!(text)))
            .collect(),
    )
}

/// A record as JSON, leaving out the rows that carry neither a badge nor a field (a row of only a sort, which no list draws).
fn record_json(record: &Record) -> Value {
    let rows: serde_json::Map<String, Value> = record
        .rows
        .iter()
        .map(|(key, row)| {
            let mut out = serde_json::Map::new();

            if !row.badges.is_empty() {
                out.insert(
                    "badges".to_owned(),
                    Value::Array(row.badges.iter().map(badge_json).collect()),
                );
            }

            if !row.fields.is_empty() {
                out.insert("fields".to_owned(), fields_json(&row.fields));
            }

            (key.clone(), Value::Object(out))
        })
        .collect();
    let mut out = json!({ "key": record.key, "at": record.at, "rows": rows });

    if let Some(error) = &record.error
        && let Some(map) = out.as_object_mut()
    {
        map.insert("error".to_owned(), json!(error));
    }

    out
}

fn without_bare_rows(mut value: Value) -> Value {
    if let Some(fields) = value.as_object_mut() {
        let at = fields
            .remove("at")
            .and_then(|at| at.as_f64())
            .unwrap_or_default();
        fields.insert("at".to_owned(), json!(at.to_string()));
    }

    if let Some(rows) = value.get_mut("rows").and_then(Value::as_object_mut) {
        rows.retain(|_, row| {
            row.as_object().is_some_and(|fields| {
                fields.contains_key("badges") || fields.contains_key("fields")
            })
        });
    }

    value
}

fn records() -> Vec<Record> {
    let gold = golden();

    list(field(&gold, "raws"))
        .iter()
        .filter_map(parse_record)
        .chain(parse_record(field(&gold, "rec2")))
        .collect()
}

#[test]
fn records_parse_as_they_did() {
    let gold = golden();
    let want: Vec<Value> = list(field(&gold, "parsed"))
        .into_iter()
        .filter(|record| !record.is_null())
        .map(without_bare_rows)
        .collect();
    let got: Vec<Value> = records()
        .iter()
        .take(want.len())
        .map(|record| without_bare_rows(record_json(record)))
        .collect();

    assert_eq!(got, want);
}

fn decor() -> ob_decor::ListDecor {
    let all = records();
    let first = all.first();
    let second = all.last();

    list_decor(&[first, second].into_iter().flatten().collect::<Vec<_>>())
}

#[test]
fn rows_merge_as_they_did() {
    let decor = decor();
    let want = field(&golden(), "decor").clone();
    let rows: serde_json::Map<String, Value> = decor
        .rows
        .iter()
        .filter(|(_, row)| !row.badges.is_empty() || !row.fields.is_empty())
        .map(|(key, row)| {
            (
                key.clone(),
                json!({ "badges": row.badges.iter().map(badge_json).collect::<Vec<_>>(), "fields": fields_json(&row.fields) }),
            )
        })
        .collect();
    let mut want_rows = field(&want, "rows")
        .as_object()
        .cloned()
        .unwrap_or_default();
    want_rows.retain(|_, row| {
        !(row["badges"].as_array().is_some_and(Vec::is_empty)
            && row["fields"]
                .as_object()
                .is_some_and(serde_json::Map::is_empty))
    });

    assert_eq!(decor.columns, names_of(field(&want, "columns")));
    assert_eq!(Value::Object(rows), Value::Object(want_rows));
}

#[test]
fn columns_and_cells_match() {
    let gold = golden();
    let decor = decor();

    for (at, room) in [200, 40, 30, 10].into_iter().enumerate() {
        let got = field_columns(Some(&decor), room, 20);
        let want: Vec<Value> = list(nth(field(&gold, "cols"), at));
        let shown: Vec<Value> = got
            .iter()
            .map(|column| json!({ "name": column.name, "width": column.width }))
            .collect();

        assert_eq!(shown, want, "room {room}");
        assert_eq!(
            field_header(&got),
            nth(field(&gold, "header"), at).as_str().unwrap_or_default()
        );
        assert_eq!(
            field_cells(&got, decor.rows.get("ENG-1")),
            nth(field(&gold, "cells0"), at).as_str().unwrap_or_default()
        );
        assert_eq!(
            field_cells(&got, None),
            nth(field(&gold, "cells1"), at).as_str().unwrap_or_default()
        );
    }
}

#[test]
fn badges_fit_as_they_did() {
    let gold = golden();
    let badges = vec![
        Badge {
            text: "ci ok".to_owned(),
            color: Some(Color::Green),
        },
        Badge {
            text: "needs review".to_owned(),
            color: None,
        },
        Badge {
            text: "p1".to_owned(),
            color: Some(Color::Red),
        },
    ];

    for case in list(field(&gold, "fits")) {
        let room = usize::try_from(case["room"].as_u64().unwrap_or(0)).unwrap_or(0);
        let got = fit_with_badges(case["text"].as_str().unwrap_or_default(), &badges, room);

        assert_eq!(
            json!({ "text": got.text, "badges": got.badges.iter().map(badge_json).collect::<Vec<_>>(), "pad": got.pad }),
            case["out"],
            "room {room}"
        );
    }

    for case in list(field(&gold, "cells")) {
        let width = usize::try_from(case["w"].as_u64().unwrap_or(0)).unwrap_or(0);
        let cell = title_cell(case["t"].as_str().unwrap_or_default(), &badges, width);

        assert_eq!(
            plain_cell(&cell),
            case["plain"].as_str().unwrap_or_default()
        );
        assert_eq!(
            painted_tail(&cell),
            case["tail"].as_str().unwrap_or_default()
        );
        assert_eq!(badges_of(&case["cell"]["badges"]), cell.badges);
    }

    let bare = title_cell("no badges at all here", &[], 10);

    assert_eq!(
        (bare.title.as_str(), bare.pad.as_str()),
        (
            field(field(&gold, "none"), "title")
                .as_str()
                .unwrap_or_default(),
            ""
        )
    );
}

#[test]
fn runs_are_due_as_they_were() {
    for case in list(&golden()["dues"]) {
        let last = case["last"].as_object().map(|last| Started {
            key: last["key"].as_str().unwrap_or_default().to_owned(),
            at: last["at"].as_f64().unwrap_or_default(),
        });

        assert_eq!(
            run_due(
                last.as_ref(),
                case["key"].as_str().unwrap_or_default(),
                case["now"].as_f64().unwrap_or_default(),
                case["refresh"].as_f64().unwrap_or_default(),
                case["at"].as_f64(),
            ),
            case["due"].as_bool().unwrap_or_default(),
            "{case}"
        );
    }
}
