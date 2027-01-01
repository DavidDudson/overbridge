//! The work item a claimed branch names, for `top refresh`, with the title and lineage caches.

use std::path::Path;

use ob_config::item_id_of;
use serde_json::Value;

use crate::prlist_refresh::Gh;
use crate::shared_read::Shared;
use crate::top_json::{Json, Unserved, parse};
use crate::top_port::{Facts, ItemRead, ItemSettings, Node, TopProvider};

/// A refetch waits until the stored title or lineage is this old (ms).
const TTL_MS: i64 = 10 * 60_000;

/// The `project-management` block of a repo's config, as far as a refresh reads it.
pub(crate) struct Pm {
    block: Value,
    provider: TopProvider,
    settings: ItemSettings,
}

/// What a refresh keeps of the item: the headline, the title and the hierarchy rows.
#[derive(Default)]
pub(crate) struct Item {
    pub(crate) headline: Option<String>,
    pub(crate) title: Option<String>,
    pub(crate) links: Vec<Json>,
}

impl Pm {
    /// `projectManagement`; None when unset, Err for a block its provider cannot read an id with.
    pub(crate) fn of(config: &Value, providers: &[TopProvider]) -> Result<Option<Self>, ()> {
        let Some(block) = config.get("projectManagement").filter(|pm| !pm.is_null()) else {
            return Ok(None);
        };
        let name = block.get("name").and_then(Value::as_str);
        let provider = *providers
            .iter()
            .find(|provider| Some(provider.name) == name)
            .ok_or(())?;
        let settings = (provider.settings)(block).ok_or(())?;

        Ok(Some(Self {
            block: block.clone(),
            provider,
            settings,
        }))
    }

    /// The item a branch names, empty when it names none.
    pub(crate) fn item_id(&self, branch: &str) -> String {
        item_id_of(Some(&self.block), Some(branch))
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

fn facts_entries(facts: &Facts) -> impl Iterator<Item = (String, Json)> {
    [
        ("category", &facts.category),
        ("assignee", &facts.assignee),
        ("kind", &facts.kind),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name.to_owned(), Json::Str(value.clone()?))))
    .chain(
        facts
            .hidden
            .then(|| ("hidden".to_owned(), Json::Bool(true))),
    )
    .chain((facts.age_ms > 0).then(|| ("ageMs".to_owned(), Json::Int(facts.age_ms.to_string()))))
}

/// The stored row of a node.
fn node_json(node: &Node) -> Json {
    let text = |value: &str| Json::Str(value.to_owned());

    let fields = [
        ("id".to_owned(), text(&node.id)),
        ("title".to_owned(), text(&node.title)),
        ("status".to_owned(), text(&node.status)),
        ("url".to_owned(), text(&node.url)),
    ];

    Json::Obj(
        fields
            .into_iter()
            .chain(labels_entry(&node.labels))
            .chain(facts_entries(&node.facts))
            .collect(),
    )
}

fn node_of(row: &Json) -> Option<Node> {
    let text = |name: &str| row.get(name).and_then(Json::as_str).map(str::to_owned);

    Some(Node {
        id: text("id")?,
        title: text("title")?,
        status: text("status")?,
        url: text("url")?,
        labels: names_of(row.get("labels")),
        facts: Facts {
            category: text("category"),
            assignee: text("assignee"),
            kind: text("kind"),
            hidden: matches!(row.get("hidden"), Some(Json::Bool(true))),
            age_ms: match row.get("ageMs") {
                Some(Json::Int(age)) => age.parse().unwrap_or(0),
                _ => 0,
            },
        },
    })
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
    pm: &Pm,
    source: &mut ItemRead<'_>,
    meta: &Path,
    (key, id): (&str, &str),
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

    match (pm.provider.title)(&pm.settings, source, id) {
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
    pm: &Pm,
    source: &mut ItemRead<'_>,
    rd: &Read<'_>,
    (key, id): (&str, &str),
    now: i64,
) -> Option<Vec<Node>> {
    let file = rd.meta.join("lineage.json");
    let mut stored = read_store(&file)?;
    let held = find(&stored, key);
    let held_nodes: Vec<Node> = held
        .as_ref()
        .and_then(|entry| match entry.get("nodes")? {
            Json::Arr(rows) => rows.iter().map(node_of).collect::<Option<Vec<_>>>(),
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
    let fetched = (pm.provider.lineage)(&pm.settings, source, id)?;

    if fetched.is_empty() {
        return Some(held_nodes);
    }
    let rows = Json::Arr(fetched.iter().map(node_json).collect());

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
    let mut source = ItemRead {
        gh: rd.gh,
        dir: rd.dir,
        repo: None,
        shared: rd.shared,
        fresh: rd.force,
    };
    let page = |source: &mut ItemRead<'_>, id: &str| (pm.provider.page)(&pm.settings, source, id);
    let now = rd.gh.now();
    let key = format!("{}:{}:{id}", pm.provider.name, pm.settings.project);
    let title = title_of(pm, &mut source, rd.meta, (&key, &id), now)?;
    let link = page(&mut source, &id).ok_or(Unserved)?;
    let nodes =
        lineage_of(pm, &mut source, rd, (&format!("{key}:{link}"), &id), now).ok_or(Unserved)?;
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
            .filter(|node| !node.facts.hidden)
            .map(|node| {
                let url = if node.url.is_empty() {
                    page(&mut source, &node.id)?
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
    use serde_json::{Value, json};

    use ob_tickets::{Style, Tickets};

    use super::Pm;
    use crate::top_port::{ItemSettings, TopProvider};

    const PLAIN: Style = Style {
        normalize: |_, id| id.to_owned(),
        workspace: String::new,
        next_workspace: || None,
    };

    /// A provider that takes any block.
    const ANY: TopProvider = TopProvider {
        name: "github",
        settings: |_| {
            Some(ItemSettings {
                project: "acme/widget".to_owned(),
                tickets: Tickets::new(PLAIN, "acme/widget", None),
            })
        },
        page: |_, _, _| None,
        title: |_, _, _| None,
        lineage: |_, _, _| None,
    };

    #[rstest]
    #[case::plain(json!({"name": "github", "project": "acme/widget"}), Some("8"))]
    #[case::fitting_template(
        json!({"name": "github", "project": "acme/widget", "branch": "feat/{number}-{slug}"}),
        Some("8")
    )]
    #[case::no_provider(json!({"name": "other"}), None)]
    fn reads_the_item_only_from_a_block_its_provider_takes(
        #[case] block: Value,
        #[case] want: Option<&str>,
    ) {
        let pm = Pm::of(&json!({"projectManagement": block}), &[ANY])
            .ok()
            .flatten();

        assert_eq!(pm.map(|pm| pm.item_id("feat/8-x")).as_deref(), want);
    }
}
