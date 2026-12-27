//! The work item a claimed branch names, for `top refresh`: GitHub and Jira providers, and the title and lineage caches.

use std::path::Path;
use std::time::Duration;

use ob_config::{Tracker, item_id_of, tracker};
use serde_json::Value;

use crate::prlist_refresh::Gh;
use crate::shared_read::{self, Shared};
use crate::top_json::{Json, Unserved, parse};

/// A refetch waits until the stored title or lineage is this old (ms).
const TTL_MS: i64 = 10 * 60_000;

const LIMIT: Duration = Duration::from_secs(60);

/// How many levels a Jira lineage climbs at most.
const MAX_LINEAGE: usize = 5;

/// The `project-management` block of a repo's config, as far as a refresh reads it.
pub(crate) struct Pm {
    block: Value,
    github: bool,
    project: String,
    base: Option<String>,
}

/// What a refresh keeps of the item: the headline, the title and the hierarchy rows.
#[derive(Default)]
pub(crate) struct Item {
    pub(crate) headline: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) links: Vec<Json>,
}

impl Pm {
    /// `projectManagement`; None when unset, Err for a block no id can be read with or a Jira one with no `url`.
    pub(crate) fn of(config: &Value) -> Result<Option<Self>, ()> {
        let Some(block) = config.get("projectManagement").filter(|pm| !pm.is_null()) else {
            return Ok(None);
        };
        let text = |key: &str| block.get(key).and_then(Value::as_str);
        let base = text("url").map(|url| url.trim_end_matches('/').to_owned());
        let (github, project) = match tracker(block).ok_or(())? {
            Tracker::Github => (true, text("project").ok_or(())?.to_owned()),
            Tracker::Jira(key) if base.is_some() => (false, key),
            Tracker::Jira(_) => return Err(()),
        };

        Ok(Some(Self {
            block: block.clone(),
            github,
            project,
            base,
        }))
    }

    /// The item a branch names, empty when it names none.
    pub(crate) fn item_id(&self, branch: &str) -> String {
        item_id_of(Some(&self.block), Some(branch))
    }

    const fn name(&self) -> &'static str {
        if self.github { "github" } else { "jira" }
    }

    fn normalize(&self, id: &str) -> String {
        if self.github {
            id.trim_start_matches('#').to_owned()
        } else if !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()) {
            format!("{}-{id}", self.project)
        } else {
            id.to_uppercase()
        }
    }
}

struct Ticket {
    summary: Option<String>,
    status: Option<String>,
    parent: Option<String>,
    labels: Vec<String>,
}

struct Node {
    id: String,
    title: String,
    status: String,
    url: String,
    labels: Vec<String>,
}

/// The names of a label list: plain strings, or objects with a `name`.
fn names_of(labels: Option<&Json>) -> Vec<String> {
    match labels {
        Some(Json::Arr(labels)) => labels
            .iter()
            .filter_map(|label| label.as_str().or_else(|| label.get("name")?.as_str()))
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// The `labels` entry, left out when there are none.
fn labels_entry(labels: &[String]) -> Option<(String, Json)> {
    (!labels.is_empty()).then(|| {
        let labels = labels.iter().cloned().map(Json::Str).collect();

        ("labels".to_owned(), Json::Arr(labels))
    })
}

impl Node {
    fn json(&self) -> Json {
        let text = |value: &str| Json::Str(value.to_owned());

        let fields = [
            ("id".to_owned(), text(&self.id)),
            ("title".to_owned(), text(&self.title)),
            ("status".to_owned(), text(&self.status)),
            ("url".to_owned(), text(&self.url)),
        ];

        Json::Obj(
            fields
                .into_iter()
                .chain(labels_entry(&self.labels))
                .collect(),
        )
    }

    fn from_json(row: &Json) -> Option<Self> {
        let text = |name: &str| row.get(name).and_then(Json::as_str).map(str::to_owned);

        Some(Self {
            id: text("id")?,
            title: text("title")?,
            status: text("status")?,
            url: text("url")?,
            labels: names_of(row.get("labels")),
        })
    }
}

/// Everything the provider reads goes through the injected `gh` (and `jira`) in the repo's folder.
struct Provider<'a> {
    pm: &'a Pm,
    gh: &'a dyn Gh,
    dir: &'a Path,
    repo: Option<String>,
    shared: Shared<'a>,
    fresh: bool,
}

impl Provider<'_> {
    fn out(&self, cmd: &[&str]) -> Option<String> {
        let words: Vec<String> = cmd.iter().map(|word| (*word).to_owned()).collect();
        let done = self.gh.run_in(&words, self.dir, LIMIT)?;
        let text = done.stdout.trim().to_owned();

        (done.ok && !text.is_empty()).then_some(text)
    }

    /// `owner/repo`: the project, or looked up from the folder the first time a project number needs it.
    fn repo(&mut self) -> Option<String> {
        if let Some(found) = &self.repo {
            return Some(found.clone());
        }
        let found = if self.pm.project.contains('/') {
            self.pm.project.clone()
        } else {
            self.out(&[
                "gh",
                "repo",
                "view",
                "--json",
                "nameWithOwner",
                "-q",
                ".nameWithOwner",
            ])?
        };

        self.repo = Some(found.clone());

        Some(found)
    }

    fn link(&mut self, id: &str) -> Option<String> {
        if self.pm.github {
            Some(format!(
                "https://github.com/{}/issues/{}",
                self.repo()?,
                self.pm.normalize(id)
            ))
        } else {
            Some(format!(
                "{}/browse/{}",
                self.pm.base.as_deref()?,
                self.pm.normalize(id)
            ))
        }
    }

    fn shared_item(&self, repo: &str, number: &str, fresh: bool) -> shared_read::Item {
        number
            .parse()
            .map_or(shared_read::Item::Unserved, |number| {
                shared_read::item(self.shared, repo, number, fresh)
            })
    }

    fn title(&mut self, id: &str) -> Option<String> {
        if self.pm.github {
            let repo = self.repo()?;
            match self.shared_item(&repo, &self.pm.normalize(id), false) {
                shared_read::Item::Found(item) => return Some(item.title),
                shared_read::Item::Unread => return None,
                shared_read::Item::Unserved => {}
            }

            self.out(&[
                "gh",
                "issue",
                "view",
                &self.pm.normalize(id),
                "-R",
                &repo,
                "--json",
                "title",
                "-q",
                ".title",
            ])
        } else {
            self.ticket(id)?.summary.filter(|text| !text.is_empty())
        }
    }

    fn ticket(&self, id: &str) -> Option<Ticket> {
        let text = self.out(&["jira", "issue", "view", &self.pm.normalize(id), "--raw"])?;
        let raw = parse(&text)?;
        let at = |path: &[&str]| {
            let mut node = &raw;

            for key in path {
                node = node.get(key)?;
            }

            node.as_str().map(str::to_owned)
        };

        Some(Ticket {
            summary: at(&["fields", "summary"]),
            status: at(&["fields", "status", "name"]),
            parent: at(&["fields", "parent", "key"]),
            labels: names_of(raw.get("fields").and_then(|fields| fields.get("labels"))),
        })
    }

    /// The item and its parents, top first; empty when it cannot be read. None when a lookup that cannot be served failed.
    fn lineage(&mut self, id: &str) -> Option<Vec<Node>> {
        if self.pm.github {
            self.issue_node(id)
        } else {
            self.climb(id)
        }
    }

    fn issue_node(&mut self, id: &str) -> Option<Vec<Node>> {
        let number = self.pm.normalize(id);

        if number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) {
            return Some(Vec::new());
        }
        let repo = self.repo()?;
        match self.shared_item(&repo, &number, self.fresh) {
            shared_read::Item::Found(item) => {
                return Some(if item.pull {
                    Vec::new()
                } else {
                    vec![Node {
                        id: number,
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
        let issue = self
            .out(&["gh", "api", &format!("repos/{repo}/issues/{number}")])
            .and_then(|text| parse(&text));
        let Some(issue) = issue else {
            return Some(Vec::new());
        };
        let (Some(title), None) = (
            issue.get("title").and_then(Json::as_str),
            issue.get("pull_request"),
        ) else {
            return Some(Vec::new());
        };
        let url = match issue.get("html_url").and_then(Json::as_str) {
            Some(url) => url.to_owned(),
            None => self.link(&number)?,
        };

        Some(vec![Node {
            id: number,
            title: title.to_owned(),
            status: issue
                .get("state")
                .and_then(Json::as_str)
                .map_or_default(str::to_lowercase),
            url,
            labels: names_of(issue.get("labels")),
        }])
    }

    fn climb(&mut self, id: &str) -> Option<Vec<Node>> {
        let mut seen: Vec<String> = Vec::new();
        let mut chain = Vec::new();
        let mut key = Some(self.pm.normalize(id));

        while let Some(current) = key.take() {
            if seen.len() >= MAX_LINEAGE || seen.contains(&current) {
                break;
            }
            let Some(ticket) = self.ticket(&current) else {
                break;
            };

            chain.push(Node {
                title: ticket.summary.unwrap_or_default(),
                status: ticket.status.unwrap_or_default(),
                url: self.link(&current)?,
                id: current.clone(),
                labels: ticket.labels,
            });
            seen.push(current);
            key = ticket.parent;
        }
        chain.reverse();

        Some(chain)
    }
}

/// A `titles.json` or `lineage.json` store: its entries in order, empty when missing or not an object; None when unreadable.
fn read_store(file: &Path) -> Option<Vec<(String, Json)>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Some(
            parse(&text)
                .and_then(|json| json.fields().map(<[(String, Json)]>::to_vec))
                .unwrap_or_default(),
        ),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

fn clock(entry: &Json) -> Option<i64> {
    match entry.get("at")? {
        Json::Int(digits) => digits.parse().ok(),
        Json::Null | Json::Bool(_) | Json::Str(_) | Json::Arr(_) | Json::Obj(_) => None,
    }
}

fn find(entries: &[(String, Json)], key: &str) -> Option<Json> {
    entries
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, entry)| entry.clone())
}

fn put(entries: &mut Vec<(String, Json)>, key: &str, value: Json) {
    match entries.iter_mut().find(|(name, _)| name == key) {
        Some(slot) => slot.1 = value,
        None => entries.push((key.to_owned(), value)),
    }
}

fn stamped(field: &str, value: Json, now: i64) -> Json {
    Json::Obj(vec![
        (field.to_owned(), value),
        ("at".to_owned(), Json::Int(now.to_string())),
    ])
}

fn write_store(file: &Path, entries: Vec<(String, Json)>) -> Option<()> {
    crate::top_refresh::write_atomic(file, &format!("{}\n", Json::Obj(entries).pretty()))
}

/// What a read of one item needs: where it runs, the stores' folder and the clock.
pub(crate) struct Read<'a> {
    pub(crate) gh: &'a dyn Gh,
    pub(crate) meta: &'a Path,
    pub(crate) dir: &'a Path,
    pub(crate) force: bool,
    pub(crate) shared: Shared<'a>,
}

/// The stored title while it is fresh, else the fetched one (stored); the old one when the fetch yields nothing.
fn title_of(
    provider: &mut Provider<'_>,
    meta: &Path,
    key: &str,
    id: &str,
    now: i64,
) -> Result<Option<String>, Unserved> {
    let file = meta.join("titles.json");
    let mut stored = read_store(&file).ok_or(Unserved)?;
    let found = find(&stored, key);
    let text_of = |entry: &Json| entry.get("title").and_then(Json::as_str).map(str::to_owned);

    if let Some(entry) = found
        .as_ref()
        .filter(|entry| clock(entry).is_some_and(|at| now.saturating_sub(at) < TTL_MS))
    {
        return Ok(text_of(entry));
    }

    match provider.title(id) {
        Some(text) => {
            put(
                &mut stored,
                key,
                stamped("title", Json::Str(text.clone()), now),
            );
            write_store(&file, stored).ok_or(Unserved)?;

            Ok(Some(text))
        }
        None => Ok(found.as_ref().and_then(text_of)),
    }
}

/// The stored hierarchy while it is fresh (a forced refresh rereads it), else the fetched one (stored).
fn lineage_of(
    provider: &mut Provider<'_>,
    rd: &Read<'_>,
    key: &str,
    id: &str,
    now: i64,
) -> Option<Vec<Node>> {
    let file = rd.meta.join("lineage.json");
    let mut stored = read_store(&file)?;
    let held = find(&stored, key);
    let held_nodes: Vec<Node> = held
        .as_ref()
        .and_then(|entry| match entry.get("nodes")? {
            Json::Arr(rows) => rows.iter().map(Node::from_json).collect::<Option<Vec<_>>>(),
            Json::Null | Json::Bool(_) | Json::Int(_) | Json::Str(_) | Json::Obj(_) => None,
        })
        .unwrap_or_default();
    let fresh = held
        .as_ref()
        .and_then(clock)
        .is_some_and(|at| now.saturating_sub(at) < TTL_MS);

    if !held_nodes.is_empty() && fresh && !rd.force {
        return Some(held_nodes);
    }
    let fetched = provider.lineage(id)?;

    if fetched.is_empty() {
        return Some(held_nodes);
    }
    let rows = Json::Arr(fetched.iter().map(Node::json).collect());

    put(&mut stored, key, stamped("nodes", rows, now));
    write_store(&file, stored)?;

    Some(fetched)
}

fn row(url: &str, node: &Node) -> Json {
    let text = |value: &str| Json::Str(value.to_owned());
    let fields = [
        ("id".to_owned(), text(&node.id)),
        ("title".to_owned(), text(&node.title)),
        ("status".to_owned(), text(&node.status)),
    ];
    let item = Json::Obj(
        fields
            .into_iter()
            .chain(labels_entry(&node.labels))
            .collect(),
    );

    Json::Obj(vec![
        ("label".to_owned(), text(&node.id)),
        ("url".to_owned(), text(url)),
        ("item".to_owned(), item),
    ])
}

/// The item `branch` names, as the headline, the title and the hierarchy rows. The outer None is a
/// read that cannot be served (an unreadable store, a failed project lookup); the inner one is a branch that names no item.
pub(crate) fn read(pm: &Pm, rd: &Read<'_>, branch: &str) -> Result<Option<Item>, Unserved> {
    let id = pm.item_id(branch);

    if id.is_empty() {
        return Ok(None);
    }
    let mut provider = Provider {
        pm,
        gh: rd.gh,
        dir: rd.dir,
        repo: None,
        shared: rd.shared,
        fresh: rd.force,
    };
    let now = rd.gh.now();
    let key = format!("{}:{}:{id}", pm.name(), pm.project);
    let title = title_of(&mut provider, rd.meta, &key, &id, now)?;
    let link = provider.link(&id).ok_or(Unserved)?;
    let nodes =
        lineage_of(&mut provider, rd, &format!("{key}:{link}"), &id, now).ok_or(Unserved)?;
    let links = if nodes.is_empty() {
        let only = Node {
            id: id.clone(),
            title: title.clone().unwrap_or_default(),
            status: String::new(),
            url: link.clone(),
            labels: Vec::new(),
        };

        vec![row(&link, &only)]
    } else {
        nodes
            .iter()
            .map(|node| {
                let url = if node.url.is_empty() {
                    provider.link(&node.id)?
                } else {
                    node.url.clone()
                };

                Some(row(&url, node))
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(Unserved)?
    };
    let title = title.filter(|text| !text.is_empty());

    Ok(Some(Item {
        headline: Some(
            title
                .as_ref()
                .map_or_else(|| id.clone(), |text| format!("{id} {text}")),
        ),
        title,
        links,
    }))
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;
    use rstest::rstest;
    use serde_json::json;

    use super::Pm;

    #[rstest]
    #[case::plain_github(json!({"name": "github", "project": "acme/widget"}), Some("8"))]
    #[case::fitting_template(
        json!({"name": "github", "project": "acme/widget", "branch": "feat/{number}-{slug}"}),
        Some("8")
    )]
    #[case::unfit_template(
        json!({"name": "github", "project": "acme/widget", "branch": "x-{id}"}),
        None
    )]
    #[case::jira_with_no_url(json!({"name": "jira", "project": "ENG"}), None)]
    fn reads_the_item_only_from_a_usable_block(
        #[case] block: serde_json::Value,
        #[case] want: Option<&str>,
    ) {
        let pm = Pm::of(&json!({"projectManagement": block})).ok().flatten();

        assert_eq!(pm.map(|pm| pm.item_id("feat/8-x")).as_deref(), want);
    }
}
