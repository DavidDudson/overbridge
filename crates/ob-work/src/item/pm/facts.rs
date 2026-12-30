//! What a config rule matches an item on: its priority, labels, fields and the items above it.

use std::collections::BTreeMap;

use ob_ids::RepoSlug;
use serde_json::Value;
use url::Url;

use super::{Kind, Provider, Refusal, is_digits};

/// How many items above one are climbed at most: a guard against a runaway chain, well above any real hierarchy.
const MAX_ANCESTORS: usize = 10;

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

fn named<'a>(
    pairs: impl IntoIterator<Item = (&'a str, &'a Value)>,
) -> BTreeMap<String, Vec<String>> {
    pairs
        .into_iter()
        .map(|(name, value)| (name.to_lowercase(), words(value)))
        .filter(|(_name, found)| !found.is_empty())
        .collect()
}

/// An issue's `type`, `milestone` and issue fields. The field endpoint is read only when the issue has values, since it names them.
fn issue_fields(
    provider: &Provider<'_>,
    path: &str,
    issue: &Value,
) -> (BTreeMap<String, Vec<String>>, bool) {
    let has_values = issue
        .get("issue_field_values")
        .and_then(Value::as_array)
        .is_some_and(|values| !values.is_empty());
    let read: Option<Vec<Value>> = if has_values {
        let said = provider
            .cli
            .run("gh", &["api", &format!("{path}/issue-field-values")]);

        said.ok
            .then(|| serde_json::from_str(&said.stdout).ok())
            .flatten()
    } else {
        Some(Vec::new())
    };
    let complete = read.is_some();
    let listed = read.unwrap_or_default();
    let own = listed.iter().filter_map(|field| {
        let name = field.get("issue_field_name")?.as_str()?;
        let value = ["multi_select_options", "single_select_option", "value"]
            .iter()
            .find_map(|key| field.get(*key).filter(|found| !found.is_null()))?;

        Some((name, value))
    });
    let builtin = ["type", "milestone"]
        .into_iter()
        .filter_map(|key| Some((key, issue.get(key)?)));

    (named(builtin.chain(own)), complete)
}

/// The `owner/repo` and number a GitHub issue API URL ends in.
pub(super) fn issue_api_target(url: &str) -> Option<(String, String)> {
    let page = Url::parse(url).ok()?;
    let mut parts = page.path_segments()?.rev();
    let (number, kind, name, owner, root) = (
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
        parts.next()?,
    );
    let slug = format!("{owner}/{name}").parse::<RepoSlug>().ok()?;

    (kind == "issues" && root == "repos" && is_digits(number))
        .then(|| (slug.to_string(), number.to_owned()))
}

/// The facts `agent-rules` match on, none when the item cannot be read.
pub(crate) fn facts(provider: &Provider<'_>, id: &str) -> Result<Option<ItemFacts>, Refusal> {
    match provider.settings.kind {
        Kind::Github => issue_facts(provider, id),
        Kind::Jira => Ok(ticket_facts(provider, id)),
    }
}

/// An issue (not a pull request) from the REST API, none when it cannot be read.
fn rest_issue(provider: &Provider<'_>, path: &str) -> Option<Value> {
    let said = provider.cli.run("gh", &["api", path]);

    if !said.ok || said.stdout.is_empty() {
        return None;
    }
    let issue: Value = serde_json::from_str(&said.stdout).ok()?;

    (issue.is_object() && issue.get("pull_request").is_none()).then_some(issue)
}

fn issue_facts(provider: &Provider<'_>, id: &str) -> Result<Option<ItemFacts>, Refusal> {
    let number = id.strip_prefix('#').unwrap_or(id);

    if !is_digits(number) {
        return Ok(None);
    }
    let repo = provider.repo()?;
    let Some(issue) = rest_issue(provider, &format!("repos/{repo}/issues/{number}")) else {
        return Ok(None);
    };
    let labels = issue
        .get("labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.get("name").and_then(Value::as_str).map(str::to_owned))
        .collect();
    let own = format!("{repo}#{number}").to_lowercase();

    let (fields, all_fields) =
        issue_fields(provider, &format!("repos/{repo}/issues/{number}"), &issue);
    let (ancestors, all_above) = issue_ancestors(provider, &issue, &[own]);

    Ok(Some(ItemFacts {
        fields,
        priority: String::new(),
        labels,
        ancestors,
        complete: all_fields && all_above,
    }))
}

/// The `owner/repo#n` ids of the issues above `issue`, nearest first, lowercased; `seen` starts with the item itself.
fn issue_ancestors(provider: &Provider<'_>, issue: &Value, seen: &[String]) -> (Vec<String>, bool) {
    let Some((owner_repo, number)) = issue
        .get("parent_issue_url")
        .and_then(Value::as_str)
        .and_then(issue_api_target)
    else {
        return (Vec::new(), true);
    };

    if seen.len() > MAX_ANCESTORS {
        return (Vec::new(), true);
    }
    let parent_id = format!("{owner_repo}#{number}").to_lowercase();

    if seen.contains(&parent_id) {
        return (Vec::new(), true);
    }
    let mut above = vec![parent_id.clone()];
    let Some(parent) = rest_issue(provider, &format!("repos/{owner_repo}/issues/{number}")) else {
        return (above, false);
    };
    let mut path = seen.to_vec();

    path.push(parent_id);
    let (higher, complete) = issue_ancestors(provider, &parent, &path);
    above.extend(higher);

    (above, complete)
}

fn ticket_facts(provider: &Provider<'_>, id: &str) -> Option<ItemFacts> {
    let key = provider.normalize(id);
    let raw = provider.ticket(&key)?;
    let text = |pointer: &str| {
        raw.pointer(pointer)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let labels = raw
        .pointer("/fields/labels")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().map(str::to_owned))
        .collect();

    let fields = named(
        raw.get("fields")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(name, value)| (name.as_str(), value)),
    );

    let (ancestors, complete) = ticket_ancestors(provider, text("/fields/parent/key"), &[key]);

    Some(ItemFacts {
        fields,
        priority: text("/fields/priority/name").unwrap_or_default(),
        labels,
        ancestors,
        complete,
    })
}

/// `parent` and the keys above it, nearest first; each ticket names its parent, so an unreadable ticket still counts.
fn ticket_ancestors(
    provider: &Provider<'_>,
    parent: Option<String>,
    seen: &[String],
) -> (Vec<String>, bool) {
    let Some(key) = parent.filter(|found| !seen.contains(found) && seen.len() <= MAX_ANCESTORS)
    else {
        return (Vec::new(), true);
    };
    let read = provider.ticket(&key);
    let above = read.as_ref().and_then(|raw| {
        raw.pointer("/fields/parent/key")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let mut path = seen.to_vec();

    path.push(key.clone());
    let mut found = vec![key];

    let (higher, complete) = ticket_ancestors(provider, above, &path);
    found.extend(higher);

    (found, complete && read.is_some())
}
