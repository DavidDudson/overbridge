//! What a config rule matches an item on: its priority, labels, fields and the items above it.

use std::collections::BTreeMap;

use serde_json::Value;

/// How many items above one are climbed at most: a guard against a runaway chain, well above any real hierarchy.
pub const MAX_ANCESTORS: usize = 10;

/// What is known about an item for rule matching.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFacts {
    /// The item's priority name, empty for a tracker or an item that has none.
    pub priority: String,
    pub labels: Vec<String>,
    /// The ids of the items above it, nearest first: `owner/repo#n` on GitHub, a ticket key on Jira.
    pub ancestors: Vec<String>,
    /// The item's other fields by lowercased name, each with its values: a Jira field key, or a GitHub issue field, `type` or `milestone`.
    pub fields: BTreeMap<String, Vec<String>>,
    /// Whether every read behind these facts answered; a failed field or parent read leaves them partial.
    pub complete: bool,
}

/// The words a field's value holds: itself, its `name`, `value` or `displayName`, or those of each entry of a list.
fn words(value: &Value) -> Vec<String> {
    match value {
        Value::String(text) => vec![text.clone()],
        Value::Number(_) | Value::Bool(_) => vec![value.to_string()],
        Value::Array(items) => items.iter().flat_map(words).collect(),
        Value::Object(object) => ["name", "value", "displayName", "title"]
            .iter()
            .find_map(|key| object.get(*key))
            .map_or_default(words),
        Value::Null => Vec::new(),
    }
}

/// The non-empty values of named fields, by lowercased name.
pub fn named<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a Value)>,
) -> BTreeMap<String, Vec<String>> {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_lowercase(), words(value)))
        .filter(|(_name, found)| !found.is_empty())
        .collect()
}
