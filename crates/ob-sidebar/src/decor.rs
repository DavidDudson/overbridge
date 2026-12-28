//! What the root config's decorators add to a card. obd runs them and the pane reads their records; these rules take the records as data.

use std::collections::{BTreeMap, BTreeSet};

use ob_cli::natural;
use ob_proto::gui::{AgentState, Sidebar, SidebarRow};
use ob_state::Group;
use serde::{Deserialize, Serialize};

use crate::entry::{Badge, Decor, Entry, Section};
use crate::lane::Lane;

/// Badges a card keeps from all its decorators together.
const MAX_BADGES: usize = 4;

/// One claimed repo of a workspace, as a decorator sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRepo {
    pub repo: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pr: Option<u64>,
}

/// One workspace, as a decorator sees it: what its card already shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InputRow {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lane: Option<String>,
    pub repos: Vec<InputRepo>,
}

/// What a decorator said about one workspace.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct DecorRow {
    #[serde(default)]
    pub badges: Vec<Badge>,
    #[serde(default)]
    pub sort: Option<f64>,
    #[serde(default)]
    pub group: Option<String>,
}

/// A decorator's last run: its rows by workspace, and why it failed when it did.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
pub struct DecorRecord {
    #[serde(default)]
    pub rows: BTreeMap<String, DecorRow>,
    #[serde(default)]
    pub error: Option<String>,
}

/// What a decorator is given: the workspace cards of the server's sidebar view it sees, by name.
///
/// Review environments, iceboxed workspaces and the names in `unseen` (admin workspaces, removals) are left out.
#[must_use]
pub fn decor_input(
    view: &Sidebar,
    unseen: &BTreeSet<String>,
    waiting: &BTreeSet<String>,
) -> Vec<InputRow> {
    let mut rows: Vec<InputRow> = view
        .workspaces
        .iter()
        .filter(|row| !row.review && !row.iceboxed && !unseen.contains(&row.ws))
        .map(|row| input_row(row, waiting.contains(&row.ws)))
        .collect();

    rows.sort_by(|left, right| natural::compare(&left.name, &right.name));
    rows
}

fn input_row(row: &SidebarRow, proposals: bool) -> InputRow {
    let mut repos: Vec<InputRepo> = row
        .repos
        .iter()
        .map(|claim| InputRepo {
            repo: claim.repo.clone(),
            branch: claim.branch.clone().filter(|branch| !branch.is_empty()),
            pr: claim.pr,
        })
        .collect();

    repos.sort_by(|left, right| natural::compare(&left.repo, &right.repo));

    let item = row.item.clone().filter(|item| !item.is_empty());
    let name = row.title.clone().unwrap_or_else(|| row.ws.clone());
    let state = if proposals {
        AgentState::Waiting
    } else {
        row.agent.state
    };

    InputRow {
        name: row.ws.clone(),
        title: item
            .as_ref()
            .map_or_else(|| name.clone(), |id| format!("{id}: {name}")),
        item,
        agent: (state != AgentState::Empty)
            .then(|| serde_json::to_value(state).ok())
            .flatten()
            .and_then(|value| value.as_str().map(str::to_owned)),
        lane: row
            .group
            .as_deref()
            .and_then(Group::from_key)
            .map(|group| Lane::Group(group).decorator_value().to_owned()),
        repos,
    }
}

/// Whether decorators mark `entry`: a workspace card, not an orchestration tab, an admin workspace or a review environment.
fn is_decorated(entry: &Entry) -> bool {
    entry.section != Section::Orchestration && entry.section != Section::Reviews && !entry.admin
}

/// `name`'s decor from the records of the decorators `ids` (in config order); none when no decorator said anything about it.
fn decor_of(ids: &[String], records: &BTreeMap<String, DecorRecord>, name: &str) -> Option<Decor> {
    let mut decor = Decor::default();
    let mut said = false;

    for id in ids {
        let Some(row) = records.get(id).and_then(|record| record.rows.get(name)) else {
            continue;
        };

        said = true;
        decor.badges.extend(row.badges.iter().cloned());

        if let Some(sort) = row.sort {
            decor.sort.insert(id.clone(), sort);
        }

        if let Some(group) = &row.group {
            decor.group.insert(id.clone(), group.clone());
        }
    }

    decor.badges.truncate(MAX_BADGES);
    said.then_some(decor)
}

/// `list` with each decorated card's decor from the records of `ids`.
#[must_use]
pub fn with_decor(
    list: &[Entry],
    ids: &[String],
    records: &BTreeMap<String, DecorRecord>,
) -> Vec<Entry> {
    list.iter()
        .map(|entry| {
            let mut entry = entry.clone();

            if is_decorated(&entry)
                && let Some(decor) = decor_of(ids, records, &entry.tab)
            {
                entry.decor = Some(decor);
            }

            entry
        })
        .collect()
}

/// The first failed decorator, as the footer's line: `decorator oli: timed out after 10s`.
#[must_use]
pub fn decor_error(ids: &[String], records: &BTreeMap<String, DecorRecord>) -> Option<String> {
    ids.iter().find_map(|id| {
        records
            .get(id)
            .and_then(|record| record.error.as_deref())
            .filter(|error| !error.is_empty())
            .map(|error| format!("decorator {id}: {error}"))
    })
}
