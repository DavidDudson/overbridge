//! The type and labels of a work item, from the work list cache the way `src/worklist-data.ts` reads it: a row with a field of
//! the wrong type is not a row, and a cache that is missing or not one holds none.

use std::path::Path;

use serde_json::Value;

use crate::record::ItemFacts;

const STATUSES: [&str; 4] = ["todo", "in-progress", "blocked", "done"];

fn is_text(row: &Value, key: &str) -> bool {
    row.get(key).is_some_and(Value::is_string)
}

fn is_texts(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_array)
        .is_some_and(|items| items.iter().all(Value::is_string))
}

/// `isWorkRow`: every field a row has carries its type.
fn is_work_row(row: &Value) -> bool {
    row.is_object()
        && ["repo", "id", "title", "url", "updatedAt"]
            .iter()
            .all(|key| is_text(row, key))
        && row
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| STATUSES.contains(&status))
        && is_texts(row.get("blockedBy"))
        && is_texts(row.get("labels"))
        && row.get("repos").is_none_or(|repos| is_texts(Some(repos)))
        && ["parent", "epic", "epicTitle", "type"]
            .iter()
            .all(|key| row.get(key).is_none_or(Value::is_string))
        && row.get("priority").is_none_or(Value::is_number)
}

fn repos_of(row: &Value) -> Vec<&str> {
    row.get("repos").and_then(Value::as_array).map_or_else(
        || {
            row.get("repo")
                .and_then(Value::as_str)
                .into_iter()
                .collect()
        },
        |repos| repos.iter().filter_map(Value::as_str).collect(),
    )
}

/// The facts the cache in `meta` holds for `item` in `repo`; none when nothing has read the item.
#[must_use]
pub(crate) fn cached_facts(meta: &Path, repo: &str, item: &str) -> Option<ItemFacts> {
    let text = std::fs::read_to_string(meta.join("worklist.json")).ok()?;
    let cache: Value = serde_json::from_str(&text).ok()?;
    let rows = cache.get("rows")?.as_array()?;

    // a cache whose `notes` is not a list is not a cache
    cache.get("notes")?.as_array()?;

    rows.iter()
        .filter(|row| is_work_row(row))
        .find(|row| {
            row.get("id").and_then(Value::as_str) == Some(item) && repos_of(row).contains(&repo)
        })
        .map(|row| ItemFacts {
            kind: row.get("type").and_then(Value::as_str).map(str::to_owned),
            labels: row
                .get("labels")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|label| label.as_str().map(str::to_owned))
                .collect(),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    const ROW: &str = r#"{"repo":"app","id":"7","title":"t","url":"u","updatedAt":"x","status":"todo","blockedBy":[],"labels":["bug","p1"],"type":"Story"}"#;

    fn facts(cache: &str, repo: &str, item: &str) -> Option<ItemFacts> {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("worklist.json"), cache).unwrap();

        cached_facts(dir.path(), repo, item)
    }

    #[test]
    fn a_row_gives_its_type_and_labels() {
        let cache = format!(r#"{{"at":1,"rows":[{ROW}],"notes":[]}}"#);

        assert_eq!(
            facts(&cache, "app", "7"),
            Some(ItemFacts {
                kind: Some("Story".to_owned()),
                labels: vec!["bug".to_owned(), "p1".to_owned()]
            })
        );
        assert_eq!(facts(&cache, "web", "7"), None);
        assert_eq!(facts(&cache, "app", "8"), None);
    }

    #[test]
    fn a_row_serves_every_repo_it_can_start_in() {
        let row = ROW.replace(r#""type":"Story""#, r#""repos":["web","app"]"#);
        let cache = format!(r#"{{"rows":[{row}],"notes":[]}}"#);

        assert_eq!(
            facts(&cache, "web", "7"),
            Some(ItemFacts {
                kind: None,
                labels: vec!["bug".to_owned(), "p1".to_owned()]
            })
        );
    }

    #[test]
    fn a_malformed_row_or_cache_holds_nothing() {
        let bad_status = ROW.replace(r#""todo""#, r#""open""#);
        let bad_label = ROW.replace(r#""bug""#, "3");

        for cache in [
            format!(r#"{{"rows":[{bad_status}],"notes":[]}}"#),
            format!(r#"{{"rows":[{bad_label}],"notes":[]}}"#),
            format!(r#"{{"rows":[{ROW}]}}"#),
            "{nope".to_owned(),
        ] {
            assert_eq!(facts(&cache, "app", "7"), None, "{cache}");
        }
    }
}
