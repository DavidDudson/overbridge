use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::query::{nodes_of, obj_of, str_of};

const ITEM_WORDS: &str = "close[sd]?|fix(?:es|ed)?|resolve[sd]?|refs?";
const AFTER_WORDS: &str = "depends on|blocked by";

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
static HIDDEN: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->|```.*?```").ok());

fn full_ref(found: &str, repo: &str) -> String {
    if let Some(path) = found.strip_prefix("https://github.com/") {
        let mut parts = path.split('/');
        if let (Some(owner), Some(name), Some(number)) = (parts.next(), parts.next(), parts.nth(1))
        {
            return format!("{owner}/{name}#{number}").to_lowercase();
        }
    }
    match found.split_once('#') {
        Some(("", number)) => format!("{repo}#{number}").to_lowercase(),
        Some(_) => found.to_lowercase(),
        None => found.to_owned(),
    }
}

fn named(words: Option<&Regex>, body: &str, repo: &str, out: &mut Vec<String>) {
    let (Some(words), Some(one)) = (words, ONE.as_ref()) else {
        return;
    };
    for list in words.captures_iter(body).filter_map(|found| found.get(1)) {
        for found in one.find_iter(list.as_str()) {
            let full = full_ref(found.as_str(), repo);
            if !out.contains(&full) {
                out.push(full);
            }
        }
    }
}

fn visible(node: &Value) -> String {
    let body = str_of(node, "body").unwrap_or("");
    HIDDEN.as_ref().map_or_else(
        || body.to_owned(),
        |hidden| hidden.replace_all(body, " ").into_owned(),
    )
}

pub(crate) fn items_of(node: &Value, repo: &str) -> Vec<String> {
    let mut out: Vec<String> = nodes_of(node.get("closingIssuesReferences"))
        .into_iter()
        .filter_map(|issue| {
            let number = issue.get("number").and_then(Value::as_u64)?;
            let owner = obj_of(issue, "repository")
                .and_then(|found| str_of(found, "nameWithOwner"))
                .unwrap_or(repo);
            Some(format!("{owner}#{number}").to_lowercase())
        })
        .collect();
    named(ITEMS.as_ref(), &visible(node), repo, &mut out);
    out
}

pub(crate) fn after_of(node: &Value, repo: &str) -> Vec<String> {
    let mut out = Vec::new();
    named(AFTER.as_ref(), &visible(node), repo, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use rstest::rstest;
    use serde_json::json;

    use super::*;

    #[rstest]
    #[case::same_repo("Closes #12", &["acme/api#12"])]
    #[case::other_repo("refs: Acme/Web#3", &["acme/web#3"])]
    #[case::url("Fixes https://github.com/acme/web/issues/4", &["acme/web#4"])]
    #[case::jira("Resolves ENG-7", &["ENG-7"])]
    #[case::list("Closes #1, #2 and acme/web#3", &["acme/api#1", "acme/api#2", "acme/web#3"])]
    #[case::mention("see #9, encoded as UTF-8", &[])]
    #[case::template_comment("<!-- Closes #123 -->", &[])]
    #[case::code_block("```\nCloses #5\n```", &[])]
    fn a_body_names_its_work_items(#[case] body: &str, #[case] expect: &[&str]) {
        assert_eq!(items_of(&json!({ "body": body }), "acme/api"), expect);
    }

    #[test]
    fn a_closing_reference_counts_once() {
        let node = json!({ "body": "Closes #12", "closingIssuesReferences": { "nodes": [
            { "number": 12, "repository": { "nameWithOwner": "Acme/api" } }
        ] } });

        assert_eq!(items_of(&node, "acme/api"), ["acme/api#12"]);
    }

    #[rstest]
    #[case::depends("Depends on acme/web#3", &["acme/web#3"])]
    #[case::blocked("Blocked by: #4, #5", &["acme/api#4", "acme/api#5"])]
    #[case::closes_is_no_dependency("Closes #6", &[])]
    fn a_body_names_what_merges_first(#[case] body: &str, #[case] expect: &[&str]) {
        assert_eq!(after_of(&json!({ "body": body }), "acme/api"), expect);
    }
}
