//! Why a state record or a top cache file cannot be trusted (`workspaceFault` of `src/state.ts`, `topCacheFault` of `src/top.ts`).
//!
//! The keep tick leaves such a workspace alone and publishes the reason for the sidebar to show.

use std::path::Path;

use serde_json::{Map, Value};

use crate::rm_cache::top_cache_fault;

/// How JavaScript's `describeValue` words a value.
pub(crate) const fn describe(value: Option<&Value>) -> &'static str {
    match value {
        None => "missing",
        Some(Value::Null) => "null",
        Some(Value::Bool(_)) => "a boolean",
        Some(Value::Number(_)) => "a number",
        Some(Value::String(_)) => "a string",
        Some(Value::Array(_)) => "an array",
        Some(Value::Object(_)) => "an object",
    }
}

fn is_date(value: Option<&Value>) -> bool {
    value
        .and_then(Value::as_str)
        .is_some_and(|text| ob_gh::parse_utc(text).is_some())
}

fn is_count(value: &Value) -> bool {
    value
        .as_f64()
        .is_some_and(|number| number >= 0.0 && number.fract() == 0.0)
}

fn is_line_range(value: &Value) -> bool {
    let Some([first, last]) = value
        .as_array()
        .map(Vec::as_slice)
        .and_then(|pair| match pair {
            [first, last] => Some([first, last]),
            _ => None,
        })
    else {
        return false;
    };
    let whole = |number: &Value| number.as_f64().filter(|at| *at >= 1.0 && at.fract() == 0.0);

    matches!((whole(first), whole(last)), (Some(low), Some(high)) if low <= high)
}

fn is_risk_mark(value: &Value) -> bool {
    value.as_object().is_some_and(|mark| {
        ["repo", "file", "why"]
            .iter()
            .all(|key| mark.get(*key).is_some_and(Value::is_string))
            && mark.get("lines").is_none_or(is_line_range)
    })
}

fn removal_fault(record: &Map<String, Value>) -> Option<String> {
    if let Some(removing) = record.get("removing") {
        let Some(inner) = removing.as_object() else {
            return Some(format!(
                "state record has removing as {}",
                describe(Some(removing))
            ));
        };

        if !is_date(inner.get("since")) {
            return Some("state record's removing has no valid since".to_owned());
        }
    }

    if let Some(error) = record.get("removeError").filter(|error| !error.is_string()) {
        return Some(format!(
            "state record has removeError as {}",
            describe(Some(error))
        ));
    }

    if let Some(at) = record.get("removeErrorAt")
        && !is_date(Some(at))
    {
        return Some(format!(
            "state record has removeErrorAt as {}",
            describe(Some(at))
        ));
    }

    if let Some(failures) = record
        .get("removeFailures")
        .filter(|found| !is_count(found))
    {
        return Some(format!(
            "state record has removeFailures as {}",
            describe(Some(failures))
        ));
    }

    record
        .get("removalBlocked")
        .filter(|blocked| blocked.as_str() != Some("merged-unsaved"))
        .map(|blocked| format!("state record has removalBlocked as {blocked}"))
}

fn review_fault(record: &Map<String, Value>) -> Option<String> {
    let strings = |value: &Value, keys: &[&str]| {
        value.as_object().is_some_and(|inner| {
            keys.iter()
                .all(|key| inner.get(*key).is_some_and(Value::is_string))
                && inner.get("heads").is_some_and(Value::is_object)
        })
    };

    if let Some(cleanup) = record
        .get("cleanup")
        .filter(|found| !strings(found, &["reason", "at"]))
    {
        return Some(format!(
            "state record has cleanup as {}",
            describe(Some(cleanup))
        ));
    }
    let review = record.get("localReview")?;

    if !strings(review, &["summary", "at"]) {
        return Some(format!(
            "state record has localReview as {}",
            describe(Some(review))
        ));
    }
    let risks = review.get("risks")?;

    (!risks
        .as_array()
        .is_some_and(|marks| marks.iter().all(is_risk_mark)))
    .then(|| {
        format!(
            "state record has localReview.risks as {}",
            describe(Some(risks))
        )
    })
}

/// Why one workspace record cannot be trusted (a hand edit, a half-written file), or none when its shape is right.
#[must_use]
pub(crate) fn workspace_fault(record: Option<&Value>) -> Option<String> {
    let Some(map) = record.and_then(Value::as_object) else {
        return Some(format!(
            "state record is {}, not a mapping",
            describe(record)
        ));
    };

    match map.get("repos") {
        None => return Some("state record has no repos".to_owned()),
        Some(Value::Object(_)) => {}
        Some(other) => {
            return Some(format!(
                "state record has repos as {}",
                describe(Some(other))
            ));
        }
    }

    if let Some(fault) = removal_fault(map).or_else(|| review_fault(map)) {
        return Some(fault);
    }

    // `agy` passes so that a workspace made for it still lists and can be removed
    if let Some(agent) = map
        .get("agent")
        .filter(|agent| !matches!(agent.as_str(), Some("claude" | "agy")))
    {
        return Some(format!("state record has agent as {agent}"));
    }

    map.get("launch")
        .and_then(ob_ws::launch_fault)
        .map(|fault| format!("state record has a bad launch: {fault}"))
}

/// Why the top cache file of `ws` cannot be trusted, or none when it is missing or well formed.
#[must_use]
pub(crate) fn cache_fault(meta: &Path, ws: &str) -> Option<String> {
    let path = meta.join("top").join(format!("{ws}.json"));
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return None,
        Err(error) => return Some(format!("top cache: {error}")),
    };
    let raw: Value = match serde_json::from_str(&text) {
        Ok(raw) => raw,
        Err(error) => return Some(format!("top cache: {error}")),
    };

    top_cache_fault(&raw).map(|fault| format!("top cache: {fault}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    #[rstest]
    #[case::sound(json!({"repos": {}}), None)]
    #[case::not_a_mapping(json!("x"), Some("state record is a string, not a mapping"))]
    #[case::no_repos(json!({}), Some("state record has no repos"))]
    #[case::repos_list(json!({"repos": []}), Some("state record has repos as an array"))]
    #[case::removing_text(json!({"repos": {}, "removing": "x"}), Some("state record has removing as a string"))]
    #[case::removing_no_since(json!({"repos": {}, "removing": {}}), Some("state record's removing has no valid since"))]
    #[case::error_number(json!({"repos": {}, "removeError": 3}), Some("state record has removeError as a number"))]
    #[case::failures_negative(json!({"repos": {}, "removeFailures": -1}), Some("state record has removeFailures as a number"))]
    #[case::blocked_unknown(json!({"repos": {}, "removalBlocked": "x"}), Some("state record has removalBlocked as \"x\""))]
    #[case::cleanup_text(json!({"repos": {}, "cleanup": "x"}), Some("state record has cleanup as a string"))]
    #[case::review_risks(json!({"repos": {}, "localReview": {"summary": "s", "at": "t", "heads": {}, "risks": [{"repo": "r"}]}}), Some("state record has localReview.risks as an array"))]
    #[case::agent_unknown(json!({"repos": {}, "agent": "gpt"}), Some("state record has agent as \"gpt\""))]
    fn record_shapes(#[case] record: Value, #[case] want: Option<&str>) {
        assert_eq!(workspace_fault(Some(&record)).as_deref(), want);
    }

    #[test]
    fn a_missing_record_is_missing() {
        assert_eq!(
            workspace_fault(None).as_deref(),
            Some("state record is missing, not a mapping")
        );
    }

    #[test]
    fn a_cache_file_is_trusted_unless_misshapen() {
        let dir = tempfile::tempdir().expect("dir");
        let top = dir.path().join("top");

        std::fs::create_dir_all(&top).expect("top");
        std::fs::write(top.join("a.json"), r#"{"links":[],"at":1}"#).expect("a");
        std::fs::write(top.join("b.json"), r#"{"links":[],"at":"x"}"#).expect("b");
        std::fs::write(top.join("c.json"), "[]").expect("c");

        assert_eq!(
            ["a", "b", "c", "none"].map(|ws| cache_fault(dir.path(), ws)),
            [
                None,
                Some("top cache: at is a string".to_owned()),
                Some("top cache: expected a mapping, got an array".to_owned()),
                None
            ]
        );
    }
}
