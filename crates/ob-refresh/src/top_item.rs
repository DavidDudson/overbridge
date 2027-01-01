//! The work item a claimed branch names, for `top refresh`, with the title and lineage caches.

use std::path::Path;
use std::time::Duration;

use ob_config::{Tracker, item_id_of, tracker};
use ob_tickets::github::{Issue, REPO_VIEW, issue_path, issue_url, issue_view};
use ob_tickets::jira::{Ticket, lineage, view};
use ob_tickets::{Kind, Tickets, github};
use serde_json::Value;

use crate::prlist_refresh::Gh;
use crate::shared_read::{self, Shared};
use crate::top_json::{Json, Unserved, parse};

/// A refetch waits until the stored title or lineage is this old (ms).
const TTL_MS: i64 = 10 * 60_000;

const LIMIT: Duration = Duration::from_secs(60);

/// The `project-management` block of a repo's config, as far as a refresh reads it.
pub(crate) struct Pm {
    block: Value,
    tickets: Tickets,
    project: String,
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
        let kind = text("name").and_then(Kind::from_name).ok_or(())?;
        let project = match tracker(block).ok_or(())? {
            Tracker::Jira(key) => key,
            Tracker::Github => text("project").ok_or(())?.to_owned(),
        };
        let tickets = Tickets::new(kind, &project, text("url"));

        if kind == Kind::Jira && !tickets.has_url() {
            return Err(());
        }

        Ok(Some(Self {
            block: block.clone(),
            tickets,
            project,
        }))
    }

    /// The item a branch names, empty when it names none.
    pub(crate) fn item_id(&self, branch: &str) -> String {
        item_id_of(Some(&self.block), Some(branch))
    }
}

struct Node {
    id: String,
    title: String,
    status: String,
    url: String,
    labels: Vec<String>,
    facts: Facts,
}

/// What only the lineage store keeps, for the work index.
#[derive(Default)]
struct Facts {
    category: Option<String>,
    assignee: Option<String>,
    /// The tracker's issue type name.
    kind: Option<String>,
}

impl Facts {
    /// GitHub says only whether an issue is finished.
    fn github(state: &str, assignee: Option<String>) -> Self {
        Self {
            category: state
                .eq_ignore_ascii_case("closed")
                .then(|| "done".to_owned()),
            assignee,
            kind: None,
        }
    }

    fn entries(&self) -> impl Iterator<Item = (String, Json)> {
        [
            ("category", &self.category),
            ("assignee", &self.assignee),
            ("kind", &self.kind),
        ]
        .into_iter()
        .filter_map(|(name, value)| Some((name.to_owned(), Json::Str(value.clone()?))))
    }
}

/// The labels of a stored row.
fn names_of(labels: Option<&Json>) -> Vec<String> {
    match labels {
        Some(Json::Arr(labels)) => labels
            .iter()
            .filter_map(Json::as_str)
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
                .chain(self.facts.entries())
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
            facts: Facts {
                category: text("category"),
                assignee: text("assignee"),
                kind: text("kind"),
            },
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
        let found = match self.pm.tickets.repo() {
            Some(repo) => repo.to_owned(),
            None => self.out(&[&["gh"], REPO_VIEW.as_slice()].concat())?,
        };

        self.repo = Some(found.clone());

        Some(found)
    }

    fn link(&mut self, id: &str) -> Option<String> {
        let id = self.pm.tickets.normalize(id);

        match self.pm.tickets.kind() {
            Kind::Github => Some(issue_url(&self.repo()?, &id)),
            Kind::Jira => self.pm.tickets.browse(&id),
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
        match self.pm.tickets.kind() {
            Kind::Github => {
                let repo = self.repo()?;
                let number = self.pm.tickets.normalize(id);
                match self.shared_item(&repo, &number, false) {
                    shared_read::Item::Found(item) => return Some(item.title),
                    shared_read::Item::Unread => return None,
                    shared_read::Item::Unserved => {}
                }
                let words = issue_view(&number, &repo, "title", ".title");

                self.out(&[&["gh"], words.as_slice()].concat())
            }
            Kind::Jira => self
                .ticket(&self.pm.tickets.normalize(id))?
                .summary
                .filter(|text| !text.is_empty()),
        }
    }

    fn ticket(&self, key: &str) -> Option<Ticket> {
        let text = self.out(&[&["jira"], view(key).as_slice()].concat())?;

        Ticket::parse(&text)
    }

    /// The item and its parents, top first; empty when it cannot be read. None when a lookup that cannot be served failed.
    fn lineage(&mut self, id: &str) -> Option<Vec<Node>> {
        match self.pm.tickets.kind() {
            Kind::Github => self.issue_node(id),
            Kind::Jira => self.climb(id),
        }
    }

    fn issue_node(&mut self, id: &str) -> Option<Vec<Node>> {
        let id = self.pm.tickets.normalize(id);
        let Some(number) = github::number(&id) else {
            return Some(Vec::new());
        };
        let repo = self.repo()?;
        match self.shared_item(&repo, number, self.fresh) {
            shared_read::Item::Found(item) => {
                return Some(if item.pull {
                    Vec::new()
                } else {
                    let parent = item.parent.clone();
                    let mut chain = self.parents(&repo, number, parent);
                    chain.push(issue_row(number.to_owned(), *item));
                    chain
                });
            }
            shared_read::Item::Unread => return Some(Vec::new()),
            shared_read::Item::Unserved => {}
        }
        let issue = self
            .out(&["gh", "api", &issue_path(&repo, number)])
            .and_then(|text| serde_json::from_str(&text).ok())
            .and_then(|raw| Issue::from_rest(&raw));
        let Some(issue) = issue else {
            return Some(Vec::new());
        };
        let url = match issue.url {
            Some(url) => url,
            None => self.link(number)?,
        };

        Some(vec![Node {
            id: number.to_owned(),
            title: issue.title,
            facts: Facts::github(&issue.state, issue.assignee),
            status: issue.state,
            url,
            labels: issue.labels,
        }])
    }

    /// The parents of issue `number`, top first, as far as the item store serves them.
    fn parents(&self, repo: &str, number: &str, first: Option<(String, u64)>) -> Vec<Node> {
        let mut seen = vec![(repo.to_owned(), number.parse().unwrap_or_default())];
        let mut chain = Vec::new();
        let mut next = first;

        while let Some((repo_of, above)) = next.take() {
            let key = (repo_of.clone(), above);
            if chain.len() >= PARENTS_MAX || seen.contains(&key) {
                break;
            }
            seen.push(key);
            let shared_read::Item::Found(item) =
                shared_read::item(self.shared, &repo_of, above, false)
            else {
                break;
            };

            next.clone_from(&item.parent);
            // a parent in another repo keeps its repo in the id
            let id = if repo_of.eq_ignore_ascii_case(repo) {
                above.to_string()
            } else {
                format!("{repo_of}#{above}")
            };
            chain.push(issue_row(id, *item));
        }
        chain.reverse();

        chain
    }

    fn climb(&mut self, id: &str) -> Option<Vec<Node>> {
        lineage(self.pm.tickets.normalize(id), |key| self.ticket(key))
            .into_iter()
            .map(|(key, ticket)| {
                Some(Node {
                    title: ticket.summary.unwrap_or_default(),
                    status: ticket.status.unwrap_or_default(),
                    url: self.link(&key)?,
                    id: key,
                    labels: ticket.labels,
                    facts: Facts {
                        category: ticket.category,
                        assignee: ticket.assignee,
                        kind: ticket.kind,
                    },
                })
            })
            .collect()
    }
}

/// The most parents one issue is climbed through.
const PARENTS_MAX: usize = 4;

fn issue_row(id: String, item: shared_read::Issue) -> Node {
    Node {
        id,
        title: item.title,
        facts: Facts::github(&item.state, item.assignee),
        status: item.state.to_lowercase(),
        url: item.url,
        labels: item.labels,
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
    let key = format!("{}:{}:{id}", pm.tickets.kind().name(), pm.project);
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
            facts: Facts::default(),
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
