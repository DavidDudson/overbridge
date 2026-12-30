//! `findings triage`: what kind each finding is and what the agent recommends doing about it.

use serde_json::Value;

use crate::failure::Failure;
use crate::js;
use crate::record::Triage;
use crate::store::Store;

pub(crate) const EXAMPLE: &str = r#"{"id":"a1b2c3d4","category":"bug","recommend":"fix"}"#;

pub(crate) const CATEGORIES: [&str; 8] = [
    "bug", "security", "design", "test", "docs", "style", "question", "other",
];

const RECOMMENDATIONS: [&str; 4] = ["fix", "reply", "decline", "ask"];

fn pick(options: &[&'static str], value: Option<&Value>) -> Option<&'static str> {
    let wanted = value.and_then(Value::as_str)?;

    options.iter().copied().find(|option| *option == wanted)
}

fn triage_from(raw: &Value, ws: &str, now: u64) -> Result<Triage, Failure> {
    let id = js::trim(raw.get("id").and_then(Value::as_str).unwrap_or_default());
    let category = pick(&CATEGORIES, raw.get("category"));
    let recommend = pick(&RECOMMENDATIONS, raw.get("recommend"));

    match (id.is_empty(), category, recommend) {
        (false, Some(category), Some(recommend)) => Ok(Triage {
            kind: "finding-triage",
            at: now,
            ws: ws.to_owned(),
            id: id.to_owned(),
            category,
            recommend,
        }),
        _ => Err(Failure(format!(
            "a triage needs an id, a category ({}) and a recommend ({}), e.g. {EXAMPLE}, got {}",
            CATEGORIES.join(", "),
            RECOMMENDATIONS.join(", "),
            js::stringify(Some(raw))
        ))),
    }
}

/// All items or none.
pub(crate) fn triage(
    items: &[Value],
    ws: &str,
    now: u64,
    store: &Store,
) -> Result<String, Failure> {
    let known = store.known(ws);
    let checked: Vec<Result<Triage, String>> = items
        .iter()
        .map(|raw| match triage_from(raw, ws, now) {
            Err(Failure(error)) => Err(error),
            Ok(found) if !known.contains(&found.id) => Err(format!(
                "{}: no such finding in {ws}. Ids come from findings ingest or findings add",
                found.id
            )),
            Ok(found) => Ok(found),
        })
        .collect();
    let problems: Vec<&str> = checked
        .iter()
        .filter_map(|each| each.as_ref().err().map(String::as_str))
        .collect();

    if !problems.is_empty() {
        return Err(Failure(problems.join("\n")));
    }
    let done: Vec<Triage> = checked.into_iter().filter_map(Result::ok).collect();

    store.append(ws, &done)?;

    Ok(format!("triaged {} finding(s)", done.len()))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use serde_json::json;

    use super::*;

    #[test]
    fn only_a_known_finding_with_both_words_is_stored() {
        let meta = tempfile::tempdir().expect("a folder");
        let store = Store::new(meta.path());
        store
            .append(
                "w",
                &[json!({"kind": "finding", "id": "a", "at": 1, "ws": "w"})],
            )
            .expect("the finding");
        let table = [
            (
                json!({"id": "a", "category": "bug", "recommend": "fix"}),
                true,
            ),
            (
                json!({"id": "b", "category": "bug", "recommend": "fix"}),
                false,
            ),
            (
                json!({"id": "a", "category": "typo", "recommend": "fix"}),
                false,
            ),
            (json!({"id": "a", "category": "bug"}), false),
        ];

        for (raw, stored) in table {
            assert_eq!(
                triage(std::slice::from_ref(&raw), "w", 2, &store).is_ok(),
                stored,
                "{raw}"
            );
        }
        assert_eq!(store.read("w").len(), 2);
    }
}
