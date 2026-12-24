//! The type and labels of a work item, from the work list cache: rows with repo, item, type and labels, where `repos` wins over `repo`.

use std::path::Path;

use serde_json::Value;

use crate::record::ItemFacts;

const STATUSES: [&str; 4] = ["todo", "in-progress", "blocked", "done"];

fn text(row: &Value, key: &str) -> bool {
    row.get(key).is_some_and(Value::is_string)
}

fn strings(value: &Value) -> bool {
    value
        .as_array()
        .is_some_and(|list| list.iter().all(Value::is_string))
}

fn optional(row: &Value, key: &str, fits: impl Fn(&Value) -> bool) -> bool {
    row.get(key).is_none_or(fits)
}

/// A cached row with every field of a `WorkRow` that is present of its type: the rows `readWorklist` keeps.
fn is_work_row(row: &Value) -> bool {
    row.is_object()
        && ["repo", "id", "title", "url", "updatedAt"]
            .iter()
            .all(|key| text(row, key))
        && row
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|status| STATUSES.contains(&status))
        && ["blockedBy", "labels"]
            .iter()
            .all(|key| row.get(key).is_some_and(strings))
        && optional(row, "repos", strings)
        && [
            "parent",
            "epic",
            "epicTitle",
            "level",
            "initiative",
            "initiativeTitle",
            "type",
        ]
        .iter()
        .all(|key| optional(row, key, Value::is_string))
        && optional(row, "priority", Value::is_number)
}

fn repos_of(row: &Value) -> Vec<&str> {
    row.get("repos").and_then(Value::as_array).map_or_else(
        || {
            row.get("repo")
                .and_then(Value::as_str)
                .into_iter()
                .collect()
        },
        |list| list.iter().filter_map(Value::as_str).collect(),
    )
}

/// Whether the issue `key` was joined into this ticket.
fn joined(row: &Value, key: &str) -> bool {
    row.get("links")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|link| {
            link.get("kind").and_then(Value::as_str) == Some("issue")
                && link.get("id").and_then(Value::as_str) == Some(key)
        })
}

/// The facts of `item` in `repo` from the cache text, none when no valid row names both.
pub(crate) fn facts_in(cache: &str, repo: &str, item: &str) -> Option<ItemFacts> {
    let cache: Value = serde_json::from_str(cache).ok()?;
    let rows = cache.get("rows")?.as_array()?;

    // a cache with no notes list is not a cache
    cache.get("notes")?.as_array()?;

    let row = rows.iter().filter(|row| is_work_row(row)).find(|row| {
        row.get("id").and_then(Value::as_str) == Some(item) && repos_of(row).contains(&repo)
            || joined(row, &format!("{repo}#{item}"))
    })?;

    Some(ItemFacts {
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

/// `<meta>/worklist.json`'s facts of `item` in `repo`.
pub(crate) fn facts_of(meta: &Path, repo: &str, item: &str) -> Option<ItemFacts> {
    facts_in(
        &std::fs::read_to_string(meta.join("worklist.json")).ok()?,
        repo,
        item,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[test]
    fn a_joined_issue_has_its_tickets_facts() {
        let cache = r#"{"notes":[],"rows":[{"repo":"ENG","id":"ENG-1","title":"t","url":"u","updatedAt":"x","status":"todo","blockedBy":[],"labels":["a"],"links":[{"kind":"issue","id":"app#5"}]}]}"#;

        assert_eq!(
            facts_in(cache, "app", "5").map(|found| found.labels),
            Some(vec!["a".to_owned()])
        );
    }

    const ROW: &str = r#"{"repo":"app","id":"7","title":"t","url":"u","updatedAt":"x","status":"todo","blockedBy":[],"labels":["tech-debt"],"type":"Story"}"#;

    fn cache(rows: &str) -> String {
        format!(r#"{{"at":1,"rows":[{rows}],"notes":[]}}"#)
    }

    #[rstest]
    #[case::the_row(cache(ROW), "app", "7", Some(("Story", vec!["tech-debt"])))]
    #[case::another_repo(cache(ROW), "lib", "7", None)]
    #[case::another_item(cache(ROW), "app", "8", None)]
    #[case::repos_win(cache(&ROW.replace(r#""repo":"app""#, r#""repo":"app","repos":["lib"]"#)), "lib", "7", Some(("Story", vec!["tech-debt"])))]
    #[case::bad_row_dropped(cache(&ROW.replace(r#""status":"todo""#, r#""status":"odd""#)), "app", "7", None)]
    #[case::no_notes(r#"{"rows":[]}"#.to_owned(), "app", "7", None)]
    fn finds_the_facts(
        #[case] text: String,
        #[case] repo: &str,
        #[case] item: &str,
        #[case] want: Option<(&str, Vec<&str>)>,
    ) {
        let got = facts_in(&text, repo, item);

        assert_eq!(
            got.map(|facts| (facts.kind.unwrap_or_default(), facts.labels)),
            want.map(|(kind, labels)| (
                kind.to_owned(),
                labels.into_iter().map(str::to_owned).collect::<Vec<_>>()
            ))
        );
    }
}
