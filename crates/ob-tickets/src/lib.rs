//! What every tracker shares: a repo's settings, names from templates and the ports. It runs nothing and names no
//! tracker: each provider crate supplies its ids, links, command words and replies.

mod names;
mod port;

pub use names::{SLUG_MAX, labels_of, render, slug, trailing_number};
pub use ob_ids::is_project_key;
pub use port::{Done, ReadProvider, ReplyProvider, Run, Said, StatusProvider, Style};

// arch-allow(bare-primitive): classifies raw text before any id type exists
/// Whether `text` is a non-empty run of ASCII digits.
#[must_use]
pub fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// One repo's tracker settings, as far as ids and names need them.
#[derive(Debug, Clone)]
pub struct Tickets {
    style: Style,
    project: String,
    url: Option<String>,
}

impl Tickets {
    /// `url` is `project-management.url`; trailing `/` is dropped.
    #[must_use]
    pub fn new(style: Style, project: &str, url: Option<&str>) -> Self {
        Self {
            style,
            project: project.to_owned(),
            url: url.map(|url| url.trim_end_matches('/').to_owned()),
        }
    }

    #[must_use]
    pub fn project(&self) -> &str {
        &self.project
    }

    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    /// The template that becomes the default with the next major, none when the default stays.
    #[must_use]
    pub fn next_workspace(&self) -> Option<String> {
        (self.style.next_workspace)()
    }

    /// `id` as the tracker writes it.
    #[must_use]
    pub fn normalize(&self, id: &str) -> String {
        (self.style.normalize)(&self.project, id)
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
        let default = (self.style.workspace)();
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
/// An id that carries its project is unique on its own; a bare number needs its repo.
#[must_use]
pub fn item_key(repo: &str, id: &str) -> String {
    if is_project_key(id) {
        id.to_owned()
    } else {
        format!("{repo}#{id}")
    }
}
