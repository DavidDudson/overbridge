//! Issues: their ids, links, `gh` reads and what they answer.

use ob_tickets::{Style, is_digits, labels_of};
use ob_workitem::{Provider, Refusal};
use serde_json::Value;

/// How issue ids are written and what their workspaces are called.
pub(crate) const STYLE: Style = Style {
    normalize: |_, id| bare(id).to_owned(),
    // built from parts: a whole literal trips clippy's formatting-argument lint
    workspace: || ["gh-{repo", "}-{number}"].concat(),
    next_workspace: || None,
};

/// The `gh` arguments that name the repo of the folder.
pub(crate) const REPO_VIEW: [&str; 6] = [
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
pub(crate) fn bare(id: &str) -> &str {
    id.strip_prefix('#').unwrap_or(id)
}

// arch-allow(bare-primitive): reads raw id text
/// The issue number `id` names, as text safe to hand to `gh`: anything but digits could be read as a flag or
/// another issue.
#[must_use]
pub(crate) fn number(id: &str) -> Option<&str> {
    Some(bare(id)).filter(|number| is_digits(number))
}

// arch-allow(bare-primitive): reads raw id text
/// The issue number an id that is only a number names.
#[must_use]
pub(crate) fn issue_number(id: &str) -> Option<u64> {
    id.parse().ok()
}

// arch-allow(bare-primitive): the `gh` argument words
/// The `gh` arguments that print `query` of the `field` of an issue.
#[must_use]
pub(crate) const fn issue_view<'a>(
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
pub(crate) fn issue_path(repo: &str, number: &str) -> String {
    format!("repos/{repo}/issues/{number}")
}

// arch-allow(bare-primitive): the URL of raw words
/// The web page of an issue.
#[must_use]
pub(crate) fn issue_url(repo: &str, number: &str) -> String {
    format!("https://github.com/{repo}/issues/{number}")
}

/// An issue as the REST API answers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Issue {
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
    pub(crate) fn from_rest(raw: &Value) -> Option<Self> {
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
            labels: labels_of(raw.get("labels")),
            assignee: raw
                .pointer("/assignees/0/login")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
}

/// `owner/repo`: the project itself, or the repo `gh` says the folder belongs to.
pub(crate) fn repo(provider: &Provider<'_>) -> Result<String, Refusal> {
    provider.memo(|| {
        let project = provider.project();

        if project.parse::<ob_ids::RepoSlug>().is_ok() {
            return Ok(project.to_owned());
        }
        let said = provider.run("gh", &REPO_VIEW);

        if said.ok && !said.stdout.is_empty() {
            return Ok(said.stdout);
        }
        let why = if said.stderr.is_empty() {
            "gh printed nothing"
        } else {
            &said.stderr
        };

        Err(Refusal(format!(
            "github: cannot tell which repo this folder belongs to: {why}"
        )))
    })
}
