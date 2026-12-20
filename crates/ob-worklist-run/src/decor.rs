//! The decorators of the Tickets list on this machine: the rows a decorator is handed, their key, and the records read back
//! (`ticketsInput`, `ticketsKey` and `decorError` of `src/decor-lists.ts`).

use std::fmt::Write as _;

use ob_decor::{Record, list_decor, parse_record};
use ob_worklist::Ranked;
use ob_worklist_cmd::Decorated;
use serde_json::{Map, Value, json};
use sha1::{Digest as _, Sha1};

fn status_of(item: &Ranked) -> Value {
    serde_json::to_value(&item.row.status).unwrap_or(Value::Null)
}

/// What a decorator reads on stdin: the tickets, each as the list shows it.
pub(crate) fn tickets_input(list: &[Ranked]) -> Value {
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

/// A stable key of the tickets a decorator is given, in key order: a new title or status runs it again, a reorder does not.
pub(crate) fn tickets_key(list: &[Ranked]) -> String {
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

/// The rows and columns the records give, and the first failed decorator's line (`decorator <id>: <error>`).
pub(crate) fn decorated(records: &[(String, Option<Value>)]) -> Decorated {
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

    Decorated {
        decor: list_decor(&present),
        error,
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::decorated;

    #[test]
    fn records_give_rows_and_the_first_failure_names_its_decorator() {
        let ok = json!({"key": "k", "at": 1, "rows": {"app#1": {"fields": {"ci": "pass"}}}});
        let bad = json!({"key": "k", "at": 1, "rows": {}, "error": "exited 3: boom"});
        let got = decorated(&[
            ("lint".to_owned(), Some(ok)),
            ("slow".to_owned(), None),
            ("scan".to_owned(), Some(bad)),
        ]);

        assert_eq!(got.decor.columns, vec!["ci".to_owned()]);
        assert_eq!(got.decor.rows.len(), 1);
        assert_eq!(got.error.as_deref(), Some("decorator scan: exited 3: boom"));
    }
}
