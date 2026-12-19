//! A decorator's record, `<meta>/decorators/<id>.json`: its last run, read back.

use ob_termtext::{Color, fit, strip_control, text_width};
use serde_json::{Map, Value};

use crate::badge::{Badge, MAX_BADGES};

/// Longest error kept in a record.
pub const MAX_ERROR_COLS: usize = 200;
const MAX_BADGE_COLS: usize = 32;
const MAX_FIELDS: usize = 3;
const MAX_FIELD_NAME_COLS: usize = 12;
const MAX_FIELD_COLS: usize = 16;

/// What a decorator said about one row of a list; a sort or group it gave is for the sidebar and is left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub badges: Vec<Badge>,
    /// Column name to short text, in the order given.
    pub fields: Vec<(String, String)>,
}

/// A decorator's last run.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The key of the input the run was given.
    pub key: String,
    pub at: f64,
    /// By row key, in file order.
    pub rows: Vec<(String, Row)>,
    pub error: Option<String>,
}

/// `text` on one line, without control characters, cut to `cols` columns; "" when nothing is left.
#[must_use]
pub fn clean_text(text: &str, cols: usize) -> String {
    let mut spaced = String::new();
    let mut after_space = false;

    for letter in text.chars() {
        if letter.is_whitespace() || letter == '\u{feff}' {
            if !after_space {
                spaced.push(' ');
            }
            after_space = true;
        } else {
            spaced.push(letter);
            after_space = false;
        }
    }
    let stripped = strip_control(&spaced);
    let one = stripped.trim();

    if text_width(one) <= cols {
        one.to_owned()
    } else {
        fit(one, cols).trim_end().to_owned()
    }
}

fn badges_of(raw: Option<&Value>) -> Vec<Badge> {
    let Some(Value::Array(items)) = raw else {
        return Vec::new();
    };

    items
        .iter()
        .filter_map(|item| {
            let item = item.as_object()?;
            let text = clean_text(item.get("text")?.as_str()?, MAX_BADGE_COLS);

            (!text.is_empty()).then(|| Badge {
                text,
                color: item
                    .get("color")
                    .and_then(Value::as_str)
                    .and_then(Color::from_name),
            })
        })
        .take(MAX_BADGES)
        .collect()
}

fn field_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_) => None,
    }
}

fn fields_of(raw: Option<&Value>) -> Vec<(String, String)> {
    let Some(Value::Object(map)) = raw else {
        return Vec::new();
    };
    let mut fields: Vec<(String, String)> = Vec::new();

    for (raw_name, value) in map {
        if fields.len() >= MAX_FIELDS {
            break;
        }
        let Some(raw_text) = field_text(value) else {
            continue;
        };
        let name = clean_text(raw_name, MAX_FIELD_NAME_COLS);
        let text = clean_text(&raw_text, MAX_FIELD_COLS);

        if !name.is_empty() && !text.is_empty() && fields.iter().all(|(have, _)| *have != name) {
            fields.push((name, text));
        }
    }

    fields
}

fn rows_of(rows: &Map<String, Value>) -> Vec<(String, Row)> {
    rows.iter()
        .filter_map(|(key, raw)| {
            let raw = raw.as_object()?;
            let row = Row {
                badges: badges_of(raw.get("badges")),
                fields: fields_of(raw.get("fields")),
            };

            (!row.badges.is_empty() || !row.fields.is_empty()).then(|| (key.clone(), row))
        })
        .collect()
}

/// A record file of any shape: `None` unless it has a key, a time and rows.
#[must_use]
pub fn parse_record(raw: &Value) -> Option<Record> {
    let raw = raw.as_object()?;
    let error = raw
        .get("error")
        .and_then(Value::as_str)
        .map(|text| clean_text(text, MAX_ERROR_COLS))
        .filter(|text| !text.is_empty());

    Some(Record {
        key: raw.get("key")?.as_str()?.to_owned(),
        at: raw.get("at")?.as_f64()?,
        rows: rows_of(raw.get("rows")?.as_object()?),
        error,
    })
}
