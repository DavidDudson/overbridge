//! What an `agent-rules` entry matches an item on: its priority, labels and the items above it.

use serde_json::Value;
use url::Url;

use super::{Kind, Provider, Refusal, is_digits};

/// How many items above one are climbed at most: a guard against a runaway chain, well above any real hierarchy.
const MAX_ANCESTORS: usize = 10;

/// What is known about an item for `agent-rules`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemFacts {
    /// The item's priority name, empty for a tracker or an item that has none.
    pub priority: String,
    pub labels: Vec<String>,
    /// The ids of the items above it, nearest first: `owner/repo#n` on GitHub, a ticket key on Jira.
    pub ancestors: Vec<String>,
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
    let fits = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|found| found.is_ascii_alphanumeric() || matches!(found, '_' | '.' | '-'))
    };

    (kind == "issues" && root == "repos" && is_digits(number) && fits(owner) && fits(name))
        .then(|| (format!("{owner}/{name}"), number.to_owned()))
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

    Ok(Some(ItemFacts {
        priority: String::new(),
        labels,
        ancestors: issue_ancestors(provider, &issue, &[own]),
    }))
}

/// The `owner/repo#n` ids of the issues above `issue`, nearest first, lowercased; `seen` starts with the item itself.
fn issue_ancestors(provider: &Provider<'_>, issue: &Value, seen: &[String]) -> Vec<String> {
    let Some((owner_repo, number)) = issue
        .get("parent_issue_url")
        .and_then(Value::as_str)
        .and_then(issue_api_target)
    else {
        return Vec::new();
    };

    if seen.len() > MAX_ANCESTORS {
        return Vec::new();
    }
    let parent_id = format!("{owner_repo}#{number}").to_lowercase();

    if seen.contains(&parent_id) {
        return Vec::new();
    }
    let mut above = vec![parent_id.clone()];

    if let Some(parent) = rest_issue(provider, &format!("repos/{owner_repo}/issues/{number}")) {
        let mut path = seen.to_vec();

        path.push(parent_id);
        above.extend(issue_ancestors(provider, &parent, &path));
    }

    above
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

    Some(ItemFacts {
        priority: text("/fields/priority/name").unwrap_or_default(),
        labels,
        ancestors: ticket_ancestors(provider, text("/fields/parent/key"), &[key]),
    })
}

/// `parent` and the keys above it, nearest first; each ticket names its parent, so an unreadable ticket still counts.
fn ticket_ancestors(
    provider: &Provider<'_>,
    parent: Option<String>,
    seen: &[String],
) -> Vec<String> {
    let Some(key) = parent.filter(|found| !seen.contains(found) && seen.len() <= MAX_ANCESTORS)
    else {
        return Vec::new();
    };
    let above = provider.ticket(&key).and_then(|raw| {
        raw.pointer("/fields/parent/key")
            .and_then(Value::as_str)
            .map(str::to_owned)
    });
    let mut path = seen.to_vec();

    path.push(key.clone());
    let mut found = vec![key];

    found.extend(ticket_ancestors(provider, above, &path));

    found
}
