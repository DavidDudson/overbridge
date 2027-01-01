//! Issues: their ids, links, `gh` reads and what they answer.

use serde_json::Value;

use crate::is_digits;

/// The `gh` arguments that name the repo of the folder.
pub const REPO_VIEW: [&str; 6] = [
    "repo",
    "view",
    "--json",
    "nameWithOwner",
    "-q",
    ".nameWithOwner",
];

// arch-allow(bare-primitive): reads raw id text
/// `id` without its `#`.
#[must_use]
pub fn bare(id: &str) -> &str {
    id.strip_prefix('#').unwrap_or(id)
}

// arch-allow(bare-primitive): reads raw id text
/// The issue number `id` names, as text safe to hand to `gh`: anything but digits could be read as a flag or
/// another issue.
#[must_use]
pub fn number(id: &str) -> Option<&str> {
    Some(bare(id)).filter(|number| is_digits(number))
}

// arch-allow(bare-primitive): reads raw id text
/// The issue number an id that is only a number names.
#[must_use]
pub fn issue_number(id: &str) -> Option<u64> {
    id.parse().ok()
}

// arch-allow(bare-primitive): reads raw id text
/// Whether `id` reads as `7`, `#7` or `owner/repo#7`.
#[must_use]
pub fn is_reference(id: &str) -> bool {
    let plain =
        |text: &str| !text.is_empty() && !text.chars().any(|ch| ch == '#' || ch.is_whitespace());

    is_digits(id)
        || id.split_once('#').is_some_and(|(repo, number)| {
            is_digits(number)
                && (repo.is_empty()
                    || repo
                        .split_once('/')
                        .is_some_and(|(owner, name)| plain(owner) && plain(name)))
        })
}

// arch-allow(bare-primitive): the `gh` argument words
/// The `gh` arguments that print `query` of the `field` of an issue.
#[must_use]
pub const fn issue_view<'a>(
    number: &'a str,
    repo: &'a str,
    field: &'a str,
    query: &'a str,
) -> [&'a str; 9] {
    [
        "issue", "view", number, "-R", repo, "--json", field, "-q", query,
    ]
}

// arch-allow(bare-primitive): the REST path of raw words
/// The REST path of an issue.
#[must_use]
pub fn issue_path(repo: &str, number: &str) -> String {
    format!("repos/{repo}/issues/{number}")
}

// arch-allow(bare-primitive): the URL of raw words
/// The web page of an issue.
#[must_use]
pub fn issue_url(repo: &str, number: &str) -> String {
    format!("https://github.com/{repo}/issues/{number}")
}

/// An issue as the REST API answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub title: String,
    /// Lowercase.
    pub state: String,
    pub url: Option<String>,
    pub labels: Vec<String>,
    /// The first assignee's login.
    pub assignee: Option<String>,
}

impl Issue {
    /// None without a title, and for a pull request.
    #[must_use]
    pub fn from_rest(raw: &Value) -> Option<Self> {
        let title = raw.get("title")?.as_str()?;

        raw.get("pull_request").is_none().then(|| Self {
            title: title.to_owned(),
            state: raw
                .get("state")
                .and_then(Value::as_str)
                .map_or_default(str::to_lowercase),
            url: raw
                .get("html_url")
                .and_then(Value::as_str)
                .map(str::to_owned),
            labels: crate::names::labels_of(raw.get("labels")),
            assignee: raw
                .pointer("/assignees/0/login")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
}
