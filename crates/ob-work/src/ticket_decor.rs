use std::collections::HashMap;
use std::fmt::Write as _;

use ob_cli::Env;
use ob_decor::{Badge, ListDecor, Record, list_decor, parse_record};
use ob_proto::gui::{BadgeColor, WorkBadge, WorkDecor, WorkRow};
use ob_termtext::Color;
use ob_view::worklist::{Decor, RowClass, ranked};
use ob_worklist::Ranked;
use serde_json::{Map, Value, json};
use sha1::{Digest as _, Sha1};

use crate::decorate_list;

fn status_of(item: &Ranked) -> Value {
    serde_json::to_value(item.row.status).unwrap_or(Value::Null)
}

/// What a decorator reads on stdin.
fn tickets_input(list: &[Ranked]) -> Value {
    let tickets: Vec<Value> = list
        .iter()
        .map(|item| {
            let row = &item.row;
            let mut ticket = Map::new();

            ticket.insert("key".to_owned(), json!(item.key));
            ticket.insert("id".to_owned(), json!(row.id));
            ticket.insert("title".to_owned(), json!(row.title));
            ticket.insert("status".to_owned(), status_of(item));
            ticket.insert("ready".to_owned(), json!(item.ready));
            ticket.insert("repo".to_owned(), json!(row.repo));
            ticket.insert("url".to_owned(), json!(row.url));
            ticket.insert("labels".to_owned(), json!(row.labels));

            for (name, text) in [
                ("type", &row.kind),
                ("epic", &row.epic),
                ("epicTitle", &row.epic_title),
            ] {
                if let Some(found) = text.as_ref().filter(|found| !found.is_empty()) {
                    ticket.insert(name.to_owned(), json!(found));
                }
            }

            Value::Object(ticket)
        })
        .collect();

    json!({ "tickets": tickets })
}

/// A new title or status changes it; a reorder does not.
fn tickets_key(list: &[Ranked]) -> String {
    let mut sorted: Vec<&Ranked> = list.iter().collect();

    // JavaScript compares strings by UTF-16 code unit
    sorted.sort_by(|left, right| left.key.encode_utf16().cmp(right.key.encode_utf16()));

    let rows: Vec<Value> = sorted
        .iter()
        .map(|item| {
            let mut row = Map::new();

            row.insert("key".to_owned(), json!(item.key));
            row.insert("title".to_owned(), json!(item.row.title));
            row.insert("status".to_owned(), status_of(item));
            row.insert("ready".to_owned(), json!(item.ready));

            if let Some(epic) = &item.row.epic {
                row.insert("epic".to_owned(), json!(epic));
            }
            row.insert("labels".to_owned(), json!(item.row.labels));

            Value::Object(row)
        })
        .collect();
    let digest = Sha1::digest(Value::Array(rows).to_string().as_bytes());

    digest.iter().fold(String::new(), |mut out, byte| {
        // writing to a String cannot fail
        write!(out, "{byte:02x}").unwrap_or_default();

        out
    })
}

#[must_use]
pub(crate) fn read_records(records: &[(String, Option<Value>)]) -> (ListDecor, Option<String>) {
    let parsed: Vec<(&str, Option<Record>)> = records
        .iter()
        .map(|(id, raw)| (id.as_str(), raw.as_ref().and_then(parse_record)))
        .collect();
    let present: Vec<&Record> = parsed
        .iter()
        .filter_map(|(_, record)| record.as_ref())
        .collect();
    let error = parsed.iter().find_map(|(id, record)| {
        let message = record.as_ref()?.error.as_ref()?;

        Some(format!("decorator {id}: {message}"))
    });

    (list_decor(&present), error)
}

#[must_use]
pub fn decorate_tickets(
    env: &Env,
    own: &[String],
    list: &[Ranked],
) -> Option<(ListDecor, Option<String>)> {
    decorate_list(env, own, "tickets", &|| {
        (tickets_input(list), tickets_key(list))
    })
    .map(|records| read_records(&records))
}

const fn badge_color(color: Color) -> BadgeColor {
    match color {
        Color::Red => BadgeColor::Red,
        Color::Green => BadgeColor::Green,
        Color::Yellow => BadgeColor::Yellow,
        Color::Blue => BadgeColor::Blue,
        Color::Purple => BadgeColor::Purple,
        Color::Cyan => BadgeColor::Cyan,
        Color::Grey => BadgeColor::Grey,
    }
}

fn badge_of(badge: Badge) -> WorkBadge {
    WorkBadge {
        text: badge.text,
        color: badge.color.map(badge_color),
    }
}

fn served((decor, error): (ListDecor, Option<String>)) -> Decor {
    let rows: HashMap<String, WorkDecor> = decor
        .rows
        .into_iter()
        .map(|(key, row)| {
            let served = WorkDecor {
                fields: row.fields.into_iter().collect(),
                badges: row.badges.into_iter().map(badge_of).collect(),
            };

            (key, served)
        })
        .collect();

    Decor {
        columns: decor.columns,
        rows,
        error,
    }
}

#[must_use]
pub fn worklist_decor(
    env: &Env,
    own: &[String],
    rows: &[WorkRow],
    classes: &[Option<RowClass>],
) -> Option<Decor> {
    let list = ranked(rows, classes.to_vec());

    if list.is_empty() {
        return None;
    }

    decorate_tickets(env, own, &list).map(served)
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn records_reach_the_served_rows_and_the_first_failure_names_its_decorator() {
        let record = json!({
            "key": "k",
            "at": 1,
            "rows": {"app#1": {"fields": {"ci": "ok"}, "badges": [{"text": "hot", "color": "red"}]}},
        });
        let failed = json!({"key": "k", "at": 1, "rows": {}, "error": "exited 3: boom"});

        let got = served(read_records(&[
            ("board".to_owned(), Some(record)),
            ("scan".to_owned(), Some(failed)),
        ]));

        assert_eq!(
            got,
            Decor {
                columns: vec!["ci".to_owned()],
                rows: HashMap::from([(
                    "app#1".to_owned(),
                    WorkDecor {
                        fields: [("ci".to_owned(), "ok".to_owned())].into(),
                        badges: vec![WorkBadge {
                            text: "hot".to_owned(),
                            color: Some(BadgeColor::Red),
                        }],
                    },
                )]),
                error: Some("decorator scan: exited 3: boom".to_owned()),
            }
        );
    }
}
