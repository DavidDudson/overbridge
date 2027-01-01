//! The Tickets port: what tells one tracker from another, once. It runs nothing: a caller hands the words to its
//! own runner and keeps its own caching, limits and error text.

pub mod github;
pub mod jira;
mod names;

pub use names::{SLUG_MAX, render, slug, trailing_number};

/// Which tracker a repo uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Github,
    Jira,
}

impl Kind {
    /// The tracker `project-management.name` names, none for any other.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "github" => Some(Self::Github),
            "jira" => Some(Self::Jira),
            _ => None,
        }
    }

    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Github => "github",
            Self::Jira => "jira",
        }
    }
}

// arch-allow(bare-primitive): classifies raw text before any id type exists
/// Whether `text` is a non-empty run of ASCII digits.
#[must_use]
pub fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// One repo's tracker settings, as far as ids and links need them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tickets {
    kind: Kind,
    project: String,
    base: Option<String>,
}

impl Tickets {
    /// `url` is `project-management.url`; trailing `/` is dropped.
    #[must_use]
    pub fn new(kind: Kind, project: &str, url: Option<&str>) -> Self {
        Self {
            kind,
            project: project.to_owned(),
            base: url.map(|url| url.trim_end_matches('/').to_owned()),
        }
    }

    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// `123` and `#123` become `123`; with a project key `123` and `eng-123` become `ENG-123`.
    #[must_use]
    pub fn normalize(&self, id: &str) -> String {
        match self.kind {
            Kind::Github => github::bare(id).to_owned(),
            Kind::Jira if is_digits(id) => format!("{}-{id}", self.project.to_uppercase()),
            Kind::Jira => id.to_uppercase(),
        }
    }

    /// `owner/repo` when the project names one, none when only the folder can tell.
    #[must_use]
    pub fn repo(&self) -> Option<&str> {
        self.project
            .parse::<ob_ids::RepoSlug>()
            .is_ok()
            .then_some(self.project.as_str())
    }

    /// The page of a ticket, none without a `url`.
    #[must_use]
    pub fn browse(&self, key: &str) -> Option<String> {
        self.base.as_deref().map(|base| jira::browse(base, key))
    }

    #[must_use]
    pub const fn has_url(&self) -> bool {
        self.base.is_some()
    }

    /// The name of the workspace for an item of repo `repo`: `template`, or the tracker's own. `{title}` is the
    /// slug of `title`, the id when there is none.
    #[must_use]
    pub fn workspace_name(
        &self,
        id: &str,
        repo: &str,
        template: Option<&str>,
        title: Option<&str>,
    ) -> String {
        // built from parts: whole literals trip clippy's formatting-argument lint, and these are templates, not format strings
        let default = match self.kind {
            Kind::Github => ["gh-{repo", "}-{number}"].concat(),
            Kind::Jira => ["{i", "d}"].concat(),
        };
        let id = self.normalize(id);
        let title = title
            .map(|title| slug(title, SLUG_MAX))
            .filter(|title| !title.is_empty());

        render(
            template.unwrap_or(&default),
            &[
                ("id", id.as_str()),
                ("number", trailing_number(&id)),
                ("repo", repo),
                ("title", title.as_deref().unwrap_or(&id)),
            ],
        )
    }
}

// arch-allow(bare-primitive): the key of a work-list row, whose id is raw text
/// A ticket key is unique on its own; a bare number needs its repo.
#[must_use]
pub fn item_key(repo: &str, id: &str) -> String {
    if jira::is_key(id) {
        id.to_owned()
    } else {
        format!("{repo}#{id}")
    }
}

// arch-allow(bare-primitive): guesses from a recorded id that has no config beside it
/// The tracker a recorded id looks like, for history links: stricter than [`jira::is_key`] on the key.
#[must_use]
pub fn history_provider(id: &str) -> &'static str {
    let jira = id.split_once('-').is_some_and(|(key, number)| {
        key.len() >= 2
            && key.starts_with(|first: char| first.is_ascii_uppercase())
            && key
                .chars()
                .all(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit() || ch == '_')
            && is_digits(number)
    });

    if jira {
        Kind::Jira.name()
    } else if github::is_reference(id) {
        Kind::Github.name()
    } else {
        "unknown"
    }
}
