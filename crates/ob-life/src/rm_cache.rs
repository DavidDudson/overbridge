//! The top cache a removal reads (`readTopCache`, `claimedCache`, `sidebarLabel` and `prFateOf` of `src/top.ts` and `src/cleanup-log.ts`).

use std::path::Path;

use serde_json::{Map, Value};

use crate::rm_types::Claim;

pub(crate) type Record = Map<String, Value>;

/// Which kind of value a cache field must hold when it is present (`OPTIONAL_FIELDS`).
#[derive(Clone, Copy)]
enum Kind {
    Text,
    Flag,
    Number,
    Mapping,
}

const OPTIONAL_FIELDS: [(&str, Kind); 13] = [
    ("headline", Kind::Text),
    ("title", Kind::Text),
    ("message", Kind::Text),
    ("prsOpen", Kind::Flag),
    ("draftOnly", Kind::Flag),
    ("prActiveAt", Kind::Number),
    ("merged", Kind::Mapping),
    ("restCheckedAt", Kind::Number),
    ("branches", Kind::Mapping),
    ("buttons", Kind::Mapping),
    ("priority", Kind::Text),
    ("priorityIcon", Kind::Text),
    ("buttonRuns", Kind::Mapping),
];

fn fits(kind: Kind, value: &Value) -> bool {
    match kind {
        Kind::Text => value.is_string(),
        Kind::Flag => value.is_boolean(),
        Kind::Number => value.is_number(),
        Kind::Mapping => value.is_object(),
    }
}

/// `topCacheFault` is none: every field the panes read has the right type, and `links` and `at` are there.
fn is_top_cache(cache: &Record) -> bool {
    OPTIONAL_FIELDS
        .iter()
        .all(|(field, kind)| cache.get(*field).is_none_or(|value| fits(*kind, value)))
        && cache.get("links").is_some_and(Value::is_array)
        && cache.get("at").is_some_and(Value::is_number)
}

/// `topCacheFault`: why a parsed cache file is not a top cache, or none when every field the panes read has the right type.
pub(crate) fn top_cache_fault(raw: &Value) -> Option<String> {
    let Some(cache) = raw.as_object() else {
        return Some(format!(
            "expected a mapping, got {}",
            crate::keep_fault::describe(Some(raw))
        ));
    };
    let wrong = |field: &str| {
        format!(
            "{field} is {}",
            crate::keep_fault::describe(cache.get(field))
        )
    };

    OPTIONAL_FIELDS
        .iter()
        .find(|(field, kind)| cache.get(*field).is_some_and(|value| !fits(*kind, value)))
        .map(|(field, _kind)| wrong(field))
        .or_else(|| (!cache.get("links").is_some_and(Value::is_array)).then(|| wrong("links")))
        .or_else(|| (!cache.get("at").is_some_and(Value::is_number)).then(|| wrong("at")))
}

/// The cache file of `ws`: the empty cache when it is missing, unreadable or misshapen.
pub(crate) fn read_top_cache(meta: &Path, ws: &str) -> Record {
    std::fs::read_to_string(meta.join("top").join(format!("{ws}.json")))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|raw| match raw {
            Value::Object(cache) if is_top_cache(&cache) => Some(cache),
            Value::Object(_)
            | Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Array(_) => None,
        })
        .unwrap_or_default()
}

/// Whether JavaScript reads a cache field as true.
fn truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(Value::Number(number)) => number.as_f64().is_some_and(|found| found != 0.0),
        Some(Value::String(text)) => !text.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

/// `cache` without what a moved claim invalidates: `merged` and `prsOpen` describe the branches it was built for.
pub(crate) fn claimed_cache(mut cache: Record, claims: &[Claim]) -> Record {
    if !truthy(cache.get("merged")) && !truthy(cache.get("prsOpen")) {
        return cache;
    }
    let branches = cache.get("branches").and_then(Value::as_object);
    let moved = claims.iter().any(|claim| {
        claim.branch.as_deref().is_some_and(|branch| {
            branches
                .and_then(|built| built.get(&claim.repo))
                .and_then(Value::as_str)
                != Some(branch)
        })
    });

    if moved {
        cache.shift_remove("merged");
        cache.shift_remove("prsOpen");
    }

    cache
}

/// Whether the cache says every claimed PR merged (`cache.merged !== undefined`).
pub(crate) fn has_merged(cache: &Record) -> bool {
    cache.contains_key("merged")
}

/// Whether the cache says a claimed branch has an open PR.
pub(crate) fn has_open_pr(cache: &Record) -> bool {
    cache.get("prsOpen") == Some(&Value::Bool(true))
}

/// What the PRs of a finished workspace came to (`prFateOf`).
pub(crate) fn pr_fate(cache: &Record) -> Option<&'static str> {
    if has_merged(cache) {
        Some("merged")
    } else if has_open_pr(cache) {
        Some("open")
    } else {
        None
    }
}

/// `stripConventional`: a title without its conventional-commit prefix, or itself when nothing is left.
fn strip_conventional(title: &str) -> String {
    const TYPES: [&str; 11] = [
        "feat", "fix", "chore", "docs", "style", "refactor", "perf", "test", "build", "ci",
        "revert",
    ];
    let lower = title.to_ascii_lowercase();
    let kind = TYPES.iter().find(|word| lower.starts_with(**word));
    let stripped = kind.and_then(|word| {
        let mut rest = title.get(word.len()..)?;

        if let Some(open) = rest.strip_prefix('(') {
            rest = open.split_once(')')?.1;
        }

        rest = rest.strip_prefix('!').unwrap_or(rest);

        rest.strip_prefix(':')
            .map(|after| after.trim_start().to_owned())
    });
    let trimmed = stripped.as_deref().unwrap_or(title).trim();

    if trimmed.is_empty() {
        title.to_owned()
    } else {
        trimmed.to_owned()
    }
}

/// What the sidebar shows for a workspace (`sidebarLabel`): the item's title with no id and no conventional prefix, else its name.
pub(crate) fn sidebar_label(ws: &str, cache: &Record) -> String {
    let headline = cache.get("headline").and_then(Value::as_str);
    let from_headline = || {
        headline.filter(|text| text.contains(' ')).map(|text| {
            if text.starts_with(char::is_whitespace) {
                return text.to_owned();
            }

            text.trim_start_matches(|letter: char| !letter.is_whitespace())
                .trim_start()
                .to_owned()
        })
    };
    let title = cache
        .get("title")
        .and_then(Value::as_str)
        .map_or_else(from_headline, |text| Some(text.to_owned()));

    match title {
        Some(text) if !text.is_empty() => strip_conventional(&text),
        Some(_) | None => ws.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn cache(value: &Value) -> Record {
        value.as_object().cloned().unwrap_or_default()
    }

    #[rstest]
    #[case(json!({"title": "feat(ui): add dark mode"}), "add dark mode")]
    #[case(json!({"title": "Fix!: crash"}), "crash")]
    #[case(json!({"title": "feat:"}), "feat:")]
    #[case(json!({"title": "featuring x"}), "featuring x")]
    #[case(json!({"headline": "ENG-12 Add dark mode"}), "Add dark mode")]
    #[case(json!({"headline": "ENG-12"}), "w1")]
    #[case(json!({"title": "", "headline": "ENG-12 x"}), "w1")]
    #[case(json!({}), "w1")]
    fn a_label_drops_the_id_and_the_prefix(#[case] raw: Value, #[case] want: &str) {
        assert_eq!(sidebar_label("w1", &cache(&raw)), want);
    }

    #[rstest]
    #[case(json!({"links": [], "at": 1, "merged": {}}), true)]
    #[case(json!({"links": [], "merged": {}}), false)]
    #[case(json!({"links": [], "at": 1, "merged": []}), false)]
    #[case(json!({"links": [], "at": 1, "prsOpen": "yes"}), false)]
    fn a_misshapen_cache_is_the_empty_one(#[case] raw: Value, #[case] ok: bool) {
        assert_eq!(is_top_cache(&cache(&raw)), ok);
    }

    #[test]
    fn a_moved_claim_drops_what_the_old_branch_said() {
        let built =
            cache(&json!({"merged": {"app": "a"}, "prsOpen": true, "branches": {"app": "feat/x"}}));
        let claim = |branch: &str| {
            vec![Claim {
                repo: "app".to_owned(),
                branch: Some(branch.to_owned()),
                pr: None,
            }]
        };

        assert_eq!(claimed_cache(built.clone(), &claim("feat/x")), built);
        assert_eq!(
            claimed_cache(built, &claim("feat/y")),
            cache(&json!({"branches": {"app": "feat/x"}}))
        );
    }
}
