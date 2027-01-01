//! The `labels` view: every workspace a title is known for, removed ones from their outcome records.

use std::collections::{BTreeMap, BTreeSet};

use ob_proto::gui::Labels;
use ob_state::{Headline, sidebar_label};
use serde::Deserialize;
use serde_json::Value;

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Input {
    /// Each outcome record's workspace and the title it ended with.
    #[serde(default)]
    pub ended: Vec<(String, Option<String>)>,
    /// Every workspace that exists, which hides what a removal of its name recorded.
    #[serde(default)]
    pub present: BTreeSet<String>,
    /// The top cache of each workspace that has one.
    #[serde(default)]
    pub live: BTreeMap<String, Headline>,
}

/// What every screen calls `ws`, given its top cache.
#[must_use]
pub fn label_of(ws: &str, cache: Option<&Value>) -> String {
    let head = cache.and_then(|cache| Headline::deserialize(cache).ok());

    sidebar_label(ws, &head.unwrap_or_default())
}

/// A live title wins over the one a removal of the same name recorded.
#[must_use]
pub fn labels(input: Input) -> Labels {
    let live = input.live.into_iter().filter_map(|(ws, head)| {
        let label = sidebar_label(&ws, &head);

        (label != ws).then_some((ws, label))
    });

    Labels {
        labels: input
            .ended
            .into_iter()
            .filter(|(ws, _)| !input.present.contains(ws))
            .filter_map(|(ws, title)| Some((ws, title?)))
            .chain(live)
            .collect(),
    }
}
