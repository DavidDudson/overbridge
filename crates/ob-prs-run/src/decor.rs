//! The decorators of the Pull Requests list on this machine: the rows a decorator is handed, their key, and the records read back
//! (`prsInput`, `prsKey` and `decorError` of `src/decor-lists.ts`).

use std::collections::HashMap;
use std::fmt::Write as _;

use ob_decor::{Record, list_decor, parse_record};
use ob_prs_cmd::{Decorated, PrRow};
use serde_json::{Map, Value, json};
use sha1::{Digest as _, Sha1};

/// The rows a decorator reads: their link, and the reviews each carried in the cache.
pub(crate) struct Tables<'rows> {
    pub(crate) prs: &'rows [PrRow],
    pub(crate) reviews: &'rows [PrRow],
    /// Each row's cached `reviews`, by link.
    pub(crate) seen: &'rows HashMap<String, Value>,
}

fn pr_of(table: &str, row: &PrRow, seen: &HashMap<String, Value>) -> Map<String, Value> {
    let mut pr = Map::new();

    pr.insert("table".to_owned(), json!(table));
    pr.insert("repo".to_owned(), json!(row.repo));
    pr.insert("number".to_owned(), json!(row.number));
    pr.insert("url".to_owned(), json!(row.url));
    pr.insert("title".to_owned(), json!(row.title));
    pr.insert("author".to_owned(), json!(row.author));
    pr.insert("draft".to_owned(), json!(row.draft));

    if let Some(head) = row.head.as_ref().filter(|head| !head.is_empty()) {
        pr.insert("head".to_owned(), json!(head));
    }

    if let Some(decision) = row.decision.as_ref().filter(|found| !found.is_empty()) {
        pr.insert("decision".to_owned(), json!(decision));
    }

    if let Some(reviews) = seen
        .get(&row.url)
        .filter(|found| found.as_array().is_some_and(|list| !list.is_empty()))
    {
        pr.insert("reviews".to_owned(), reviews.clone());
    }

    pr
}

/// What a decorator reads on stdin: both tables' rows as cached, my PRs first.
pub(crate) fn prs_input(tables: &Tables<'_>, viewer: Option<&str>) -> Value {
    let prs: Vec<Value> = tables
        .prs
        .iter()
        .map(|row| ("mine", row))
        .chain(tables.reviews.iter().map(|row| ("reviews", row)))
        .map(|(table, row)| Value::Object(pr_of(table, row, tables.seen)))
        .collect();

    viewer.filter(|login| !login.is_empty()).map_or_else(
        || json!({ "prs": prs }),
        |login| json!({ "viewer": login, "prs": prs }),
    )
}

fn text_of<'field>(pr: &'field Value, field: &str) -> &'field str {
    pr.get(field).and_then(Value::as_str).unwrap_or_default()
}

/// A stable key of the PRs a decorator is given, in link order: a push, a review, a draft flip or a new title runs it again; a
/// reorder does not.
pub(crate) fn prs_key(input: &Value) -> String {
    let mut sorted: Vec<&Value> = input
        .get("prs")
        .and_then(Value::as_array)
        .map_or_default(|list| list.iter().collect());

    // JavaScript compares strings by UTF-16 code unit
    sorted.sort_by(|left, right| {
        let left_text = format!("{} {}", text_of(left, "table"), text_of(left, "url"));
        let right_text = format!("{} {}", text_of(right, "table"), text_of(right, "url"));

        left_text.encode_utf16().cmp(right_text.encode_utf16())
    });

    let prs: Vec<Value> = sorted
        .iter()
        .map(|pr| {
            let mut kept = Map::new();

            for field in [
                "table", "url", "title", "draft", "head", "decision", "reviews",
            ] {
                if let Some(value) = pr.get(field) {
                    kept.insert(field.to_owned(), value.clone());
                }
            }

            Value::Object(kept)
        })
        .collect();
    let mut whole = Map::new();

    if let Some(viewer) = input.get("viewer") {
        whole.insert("viewer".to_owned(), viewer.clone());
    }

    whole.insert("prs".to_owned(), Value::Array(prs));

    Sha1::digest(Value::Object(whole).to_string().as_bytes())
        .iter()
        .fold(String::new(), |mut out, byte| {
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

    use super::prs_key;

    #[test]
    fn the_key_ignores_order_and_follows_a_new_title() {
        let one = || json!({"table": "mine", "url": "u1", "title": "a", "draft": false});
        let two = || json!({"table": "reviews", "url": "u2", "title": "b", "draft": true});
        let key = prs_key(&json!({"prs": [one(), two()]}));

        assert_eq!(key, prs_key(&json!({"prs": [two(), one()]})));
        assert_eq!(key.len(), 40);

        let retitled = json!({"table": "mine", "url": "u1", "title": "c", "draft": false});

        assert_ne!(key, prs_key(&json!({"prs": [retitled, two()]})));
    }
}
