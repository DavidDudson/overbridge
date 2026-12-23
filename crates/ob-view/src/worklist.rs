//! `worklistModel` of `src/gui-model.ts`, in the pick-up order of `ob_worklist::rank`.

use std::collections::{HashMap, HashSet};

use ob_proto::gui::{Ranking, WorkRow, Worklist};
use ob_worklist::{Class, key_of, rank};
use serde::Deserialize;

/// The priority class of one row: its name and place in `priority-classes` (0 first).
#[derive(Debug, Clone, Deserialize)]
pub struct RowClass {
    pub name: String,
    pub rank: usize,
}

/// What the cache does not hold and the machine that serves it does.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Facts {
    /// One entry per cached row, in cache order; a missing one has no class.
    #[serde(default)]
    pub classes: Vec<Option<RowClass>>,
    /// The links of the silenced rows.
    #[serde(default)]
    pub silenced: HashSet<String>,
}

/// Reads the [`Facts`] of the cached rows from the machine; only the worklist view calls it.
pub type FactsOf<'a> = &'a dyn Fn(&[WorkRow]) -> Facts;

/// The inputs of `GET /view/worklist`: `worklist.json` and the facts about its rows. A row's fields beyond the model's
/// are read past, which is the projection `worklistModel` does by hand.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub cache: Worklist,
    #[serde(default)]
    pub facts: Facts,
}

/// Rows sharing a key still differ in labels, and so in class.
fn class_key(row: &WorkRow) -> (String, Vec<String>) {
    (key_of(row), row.labels.clone())
}

/// The open rows of the cached list in pick-up order, each with its ranking.
#[must_use]
pub fn worklist(input: Input) -> Worklist {
    let Input { cache, facts } = input;
    let classes: HashMap<_, _> = cache
        .rows
        .iter()
        .zip(facts.classes)
        .filter_map(|(row, class)| {
            let RowClass { name, rank } = class?;

            Some((class_key(row), Class { name, rank }))
        })
        .collect();
    let rows = rank(&cache.rows, &|row| classes.get(&class_key(row)).cloned())
        .into_iter()
        .map(|ranked| {
            let silenced = facts.silenced.contains(&ranked.row.url);

            WorkRow {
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
