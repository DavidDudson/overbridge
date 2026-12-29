//! In `ob_worklist::rank` pick-up order.

use ob_fs::armada_priority::class_of;
use std::collections::{HashMap, HashSet};

use ob_proto::gui::{Ranking, WorkDecor, WorkRow, Worklist};
use ob_worklist::{Class, Ranked, Wait, class_key, frees, key_of, rank};
use serde::Deserialize;

/// `priority-classes` name and place (0 first).
#[derive(Debug, Clone, Deserialize)]
pub struct RowClass {
    pub name: String,
    pub rank: usize,
}

/// What the serving machine holds and the cache does not.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Facts {
    /// One per cached row, in cache order.
    #[serde(default)]
    pub classes: Vec<Option<RowClass>>,
    /// By link.
    /// Each row's distance from shipping (`ob_fs::closeness`), in cache order.
    #[serde(default)]
    pub behind: Vec<u32>,
    #[serde(default)]
    pub silenced: HashSet<String>,
    #[serde(default)]
    pub decor: Option<Decor>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Decor {
    #[serde(default)]
    pub columns: Vec<String>,
    #[serde(default)]
    pub rows: HashMap<String, WorkDecor>,
    #[serde(default)]
    pub error: Option<String>,
}

#[must_use]
pub fn ranked(rows: &[WorkRow], classes: Vec<Option<RowClass>>, behind: &[u32]) -> Vec<Ranked> {
    let behind: HashMap<_, _> = rows
        .iter()
        .zip(behind)
        .map(|(row, behind)| (key_of(row), *behind))
        .collect();
    let classes: HashMap<_, _> = rows
        .iter()
        .zip(classes)
        .filter_map(|(row, class)| {
            let RowClass { name, rank } = class?;

            Some((class_key(row), Class { name, rank }))
        })
        .collect();

    rank(rows, &|row| classes.get(&class_key(row)).cloned(), &|row| {
        behind.get(&key_of(row)).copied().unwrap_or(u32::MAX)
    })
}

/// Only the worklist view calls it.
pub type FactsOf<'a> = &'a dyn Fn(&[WorkRow]) -> Facts;

/// Extra row fields are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub cache: Worklist,
    #[serde(default)]
    pub facts: Facts,
    #[serde(default)]
    pub waits: Vec<Wait>,
}

#[must_use]
pub fn worklist(input: Input) -> Worklist {
    let Input {
        cache,
        facts,
        waits,
    } = input;
    let mut decor = facts.decor.unwrap_or_default();
    let mut waiting = frees(&cache.rows, &waits);
    let places: std::collections::BTreeMap<_, u32> = cache
        .rows
        .iter()
        .zip(&facts.classes)
        .filter_map(|(row, class)| {
            let place = class_of(class.as_ref()?.rank).saturating_add(1);

            Some((key_of(row), u32::try_from(place).ok()?))
        })
        .collect();
    let rows = ranked(&cache.rows, facts.classes, &facts.behind)
        .into_iter()
        .map(|ranked| {
            let silenced = facts.silenced.contains(&ranked.row.url);

            let key = key_of(&ranked.row);

            WorkRow {
                place: places.get(&key).copied(),
                frees: waiting.remove(&key),
                decor: decor.rows.remove(&key),
                ranking: Some(Ranking {
                    rank: ranked.rank,
                    ready: ranked.ready,
                    stream: ranked.stream,
                    reasons: ranked.reasons,
                    silenced,
                }),
                ..ranked.row
            }
        })
        .collect();

    let levels = cache.levels;
    let mut notes = cache.notes;

    notes.extend(decor.error);

    Worklist {
        rows,
        notes,
        levels,
        columns: decor.columns,
        ..cache
    }
}
