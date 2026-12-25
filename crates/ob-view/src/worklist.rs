//! In `ob_worklist::rank` pick-up order.

use std::collections::{HashMap, HashSet};

use ob_proto::gui::{Ranking, WorkRow, Worklist};
use ob_worklist::{Class, Wait, class_key, frees, key_of, rank};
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
    #[serde(default)]
    pub silenced: HashSet<String>,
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
    let classes: HashMap<_, _> = cache
        .rows
        .iter()
        .zip(facts.classes)
        .filter_map(|(row, class)| {
            let RowClass { name, rank } = class?;

            Some((class_key(row), Class { name, rank }))
        })
        .collect();
    let mut waiting = frees(&cache.rows, &waits);
    let rows = rank(&cache.rows, &|row| classes.get(&class_key(row)).cloned())
        .into_iter()
        .map(|ranked| {
            let silenced = facts.silenced.contains(&ranked.row.url);

            WorkRow {
                frees: waiting.remove(&key_of(&ranked.row)),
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

    Worklist { rows, ..cache }
}
