//! What the root config's decorators add to a card (`decorInput`, `withDecor` of `src/sidebar.ts`; `decorOf`, `decorError` of
//! `src/decorators.ts`). Running them and reading their records is the pane's; these rules take the records as data.

use std::collections::BTreeMap;

use ob_cli::natural;
use serde::{Deserialize, Serialize};

use crate::entry::{Badge, Decor, Entry, Section};
use crate::lane::lane_of;

/// Badges a card keeps from all its decorators together.
const MAX_BADGES: usize = 4;

/// One claimed repo of a workspace, as the state file keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Claim {
    pub repo: String,
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub pr: Option<u64>,
}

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

/// Whether decorators see `entry`: a workspace card, not an orchestration tab, an admin workspace or a review environment.
fn is_decorated(entry: &Entry) -> bool {
    entry.section != Section::Orchestration && entry.section != Section::Reviews && !entry.admin
}

fn repos_of(claims: Option<&Vec<Claim>>) -> Vec<InputRepo> {
    let mut claims: Vec<&Claim> = claims.into_iter().flatten().collect();

    claims.sort_by(|left, right| natural::compare(&left.repo, &right.repo));
    claims
        .into_iter()
        .map(|claim| InputRepo {
            repo: claim.repo.clone(),
            branch: claim.branch.clone().filter(|branch| !branch.is_empty()),
            pr: claim.pr,
        })
        .collect()
}

/// What a decorator is given: the workspace cards it sees, by name, with each one's claims from the state.
#[must_use]
pub fn decor_input(list: &[Entry], claims: &BTreeMap<String, Vec<Claim>>) -> Vec<InputRow> {
    let mut rows: Vec<InputRow> = list
        .iter()
        .filter(|entry| is_decorated(entry))
        .map(|entry| InputRow {
            name: entry.tab.clone(),
            item: entry.item_id.clone().filter(|item| !item.is_empty()),
            title: entry.label.clone(),
            agent: entry
                .state
                .as_ref()
                .and_then(|state| serde_json::to_value(state).ok())
                .and_then(|value| value.as_str().map(str::to_owned)),
            lane: lane_of(entry).map(|lane| lane.label().to_owned()),
            repos: repos_of(claims.get(&entry.tab)),
        })
        .collect();

    rows.sort_by(|left, right| natural::compare(&left.name, &right.name));
    rows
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
