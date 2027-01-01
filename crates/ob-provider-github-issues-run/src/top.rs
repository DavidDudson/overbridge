//! The top item of a GitHub issue: its title, page and hierarchy rows.

use ob_config::{Tracker, tracker};
use ob_refresh::shared_read;
use ob_refresh::top_port::{ItemRead, ItemSettings, Node, TopProvider};
use ob_tickets::Tickets;
use serde_json::Value;

use crate::issues::{self, Issue, REPO_VIEW, STYLE, issue_path, issue_url, issue_view};

pub const TOP: TopProvider = TopProvider {
    name: "github",
    settings,
    page,
    title,
    lineage,
};

fn settings(block: &Value) -> Option<ItemSettings> {
    let Tracker::Github = tracker(block)? else {
        return None;
    };
    let text = |key: &str| block.get(key).and_then(Value::as_str);
    let project = text("project")?.to_owned();

    Some(ItemSettings {
        tickets: Tickets::new(STYLE, &project, text("url")),
        project,
    })
}

/// `owner/repo`: the project, or looked up from the folder the first time a project number needs it.
fn repo(settings: &ItemSettings, read: &mut ItemRead<'_>) -> Option<String> {
    if let Some(found) = &read.repo {
        return Some(found.clone());
    }
    let project = settings.tickets.project();
    let found = if project.parse::<ob_ids::RepoSlug>().is_ok() {
        project.to_owned()
    } else {
        read.out(&[&["gh"], REPO_VIEW.as_slice()].concat())?
    };

    read.repo = Some(found.clone());

    Some(found)
}

fn page(settings: &ItemSettings, read: &mut ItemRead<'_>, id: &str) -> Option<String> {
    let id = settings.tickets.normalize(id);

    Some(issue_url(&repo(settings, read)?, &id))
}

fn title(settings: &ItemSettings, read: &mut ItemRead<'_>, id: &str) -> Option<String> {
    let repo = repo(settings, read)?;
    let number = settings.tickets.normalize(id);

    match read.shared_item(&repo, &number, false) {
        shared_read::Item::Found(item) => return Some(item.title),
        shared_read::Item::Unread => return None,
        shared_read::Item::Unserved => {}
    }
    let words = issue_view(&number, &repo, "title", ".title");

    read.out(&[&["gh"], words.as_slice()].concat())
}

/// An issue has no parents: the item alone, none for a pull request.
fn lineage(settings: &ItemSettings, read: &mut ItemRead<'_>, id: &str) -> Option<Vec<Node>> {
    let id = settings.tickets.normalize(id);
    let Some(number) = issues::number(&id) else {
        return Some(Vec::new());
    };
    let repo = repo(settings, read)?;

    match read.shared_item(&repo, number, read.fresh) {
        shared_read::Item::Found(item) => {
            return Some(if item.pull {
                Vec::new()
            } else {
                vec![Node {
                    id: number.to_owned(),
                    title: item.title,
                    status: item.state.to_lowercase(),
                    url: item.url,
                    labels: item.labels,
                }]
            });
        }
        shared_read::Item::Unread => return Some(Vec::new()),
        shared_read::Item::Unserved => {}
    }
    let issue = read
        .out(&["gh", "api", &issue_path(&repo, number)])
        .and_then(|text| serde_json::from_str(&text).ok())
        .and_then(|raw| Issue::from_rest(&raw));
    let Some(issue) = issue else {
        return Some(Vec::new());
    };
    let url = match issue.url {
        Some(url) => url,
        None => page(settings, read, number)?,
    };

    Some(vec![Node {
        id: number.to_owned(),
        title: issue.title,
        status: issue.state,
        url,
        labels: issue.labels,
    }])
}
