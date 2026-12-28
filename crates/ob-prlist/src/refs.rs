use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use url::Url;

const ITEM_WORDS: &str = "close[sd]?|fix(?:es|ed)?|resolve[sd]?|refs?";
const AFTER_WORDS: &str = "depends on|blocked by";
const NOT_KEYS: [&str; 6] = ["AES", "CVE", "ISO", "RFC", "SHA", "UTF"];

const REF: &str = r"(?:https://github\.com/[\w.-]+/[\w.-]+/(?:issues|pull)/\d+|(?:[\w.-]+/[\w.-]+)?#\d+|(?-i:[A-Z][A-Z0-9]+-\d+))";

fn after_words(words: &str) -> Option<Regex> {
    Regex::new(&format!(
        r"(?i)\b(?:{words})\b:?[ \t]*({REF}(?:(?:[ \t]*,[ \t]*|[ \t]+and[ \t]+){REF})*)"
    ))
    .ok()
}

static ITEMS: LazyLock<Option<Regex>> = LazyLock::new(|| after_words(ITEM_WORDS));
static AFTER: LazyLock<Option<Regex>> = LazyLock::new(|| after_words(AFTER_WORDS));
static ONE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(&format!("(?i){REF}")).ok());
// PR templates carry example references inside HTML comments and code blocks
static HIDDEN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->|```.*?```").ok());

/// `owner/name#number` of a written issue or pull URL; only the lowercase prefix counts.
fn url_ref(found: &str) -> Option<String> {
    let page = found
        .starts_with("https://github.com/")
        .then(|| Url::parse(found).ok())??;
    let mut parts = page.path_segments()?;
    let (owner, name, number) = (parts.next()?, parts.next()?, parts.nth(1)?);
    Some(format!("{owner}/{name}#{number}").to_lowercase())
}

fn full_ref(found: &str, repo: &str) -> String {
    if let Some(full) = url_ref(found) {
        return full;
    }
    match found.split_once('#') {
        Some(("", number)) => format!("{repo}#{number}").to_lowercase(),
        Some(_) => found.to_lowercase(),
        None => found.to_owned(),
    }
}

fn is_standard_name(found: &str) -> bool {
    found
        .split_once('-')
        .is_some_and(|(prefix, _)| !found.contains('#') && NOT_KEYS.contains(&prefix))
}

fn named(words: Option<&Regex>, body: &str, repo: &str, out: &mut Vec<String>) {
    let (Some(words), Some(one)) = (words, ONE.as_ref()) else {
        return;
    };
    for list in words.captures_iter(body).filter_map(|found| found.get(1)) {
        for found in one.find_iter(list.as_str()) {
            let full = full_ref(found.as_str(), repo);
            if !is_standard_name(&full) && !out.contains(&full) {
                out.push(full);
            }
        }
    }
}

fn visible(node: &Map<String, Value>) -> String {
    let body = node.get("body").and_then(Value::as_str).unwrap_or("");
    HIDDEN.as_ref().map_or_else(
        || body.to_owned(),
        |hidden| hidden.replace_all(body, " ").into_owned(),
    )
}

fn closing(issue: &Value, repo: &str) -> Option<String> {
    let number = issue.get("number").and_then(Value::as_u64)?;
    let owner = issue
        .get("repository")
        .and_then(|found| found.get("nameWithOwner"))
        .and_then(Value::as_str)
        .unwrap_or(repo);
    Some(format!("{owner}#{number}").to_lowercase())
}

fn items_of(node: &Map<String, Value>, repo: &str) -> Vec<String> {
    let mut out: Vec<String> = node
        .get("closingIssuesReferences")
        .and_then(|found| found.get("nodes"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|issue| closing(issue, repo))
        .collect();
    named(ITEMS.as_ref(), &visible(node), repo, &mut out);
    out
}

fn after_of(node: &Map<String, Value>, repo: &str) -> Vec<String> {
    let mut out = Vec::new();
    named(AFTER.as_ref(), &visible(node), repo, &mut out);
    out
}

pub fn insert_refs(row: &mut Map<String, Value>, node: &Map<String, Value>) {
    let repo = node
        .get("repository")
        .and_then(|found| found.get("nameWithOwner"))
        .and_then(Value::as_str)
        .unwrap_or("");
    for (key, refs) in [
        ("items", items_of(node, repo)),
        ("after", after_of(node, repo)),
    ] {
        if !refs.is_empty() {
            row.insert(key.into(), refs.into());
        }
    }
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    fn node(value: &Value) -> Map<String, Value> {
        value.as_object().cloned().unwrap_or_default()
    }

    #[rstest]
    #[case::same_repo("Closes #12", &["acme/api#12"])]
    #[case::other_repo("refs: Acme/Web#3", &["acme/web#3"])]
    #[case::url("Fixes https://github.com/acme/web/issues/4", &["acme/web#4"])]
    #[case::jira("Resolves ENG-7", &["ENG-7"])]
    #[case::list("Closes #1, #2 and acme/web#3", &["acme/api#1", "acme/api#2", "acme/web#3"])]
    #[case::mention("see #9, encoded as UTF-8", &[])]
    #[case::standard_names("Fixes UTF-8 and SHA-256 decoding", &[])]
    #[case::template_comment("<!-- Closes #123 -->", &[])]
    #[case::code_block("```\nCloses #5\n```", &[])]
    fn a_body_names_its_work_items(#[case] body: &str, #[case] expect: &[&str]) {
        assert_eq!(
            items_of(&node(&json!({ "body": body })), "acme/api"),
            expect
        );
    }

    #[test]
    fn a_closing_reference_counts_once() {
        let found = node(
            &json!({ "body": "Closes #12", "closingIssuesReferences": { "nodes": [
            { "number": 12, "repository": { "nameWithOwner": "Acme/api" } }
        ] } }),
        );

        assert_eq!(items_of(&found, "acme/api"), ["acme/api#12"]);
    }

    #[rstest]
    #[case::depends("Depends on acme/web#3", &["acme/web#3"])]
    #[case::blocked("Blocked by: #4, #5", &["acme/api#4", "acme/api#5"])]
    #[case::closes_is_no_dependency("Closes #6", &[])]
    fn a_body_names_what_merges_first(#[case] body: &str, #[case] expect: &[&str]) {
        assert_eq!(
            after_of(&node(&json!({ "body": body })), "acme/api"),
            expect
        );
    }
}
