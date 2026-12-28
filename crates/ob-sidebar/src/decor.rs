//! What the root config's decorators add to a card. obd runs them and the pane reads their records; these rules take the records as data.

use std::collections::BTreeMap;

pub use ob_view::cards::{InputRepo, InputRow, decor_input};
use serde::Deserialize;

use crate::entry::{Badge, Decor, Entry, Section};

/// Badges a card keeps from all its decorators together.
const MAX_BADGES: usize = 4;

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
