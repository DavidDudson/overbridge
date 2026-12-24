use std::collections::BTreeMap;

use ob_proto::gui::{StateCard, Top, TopButton, TopLink};
use serde::Deserialize;
use serde_json::Value;

use crate::Ordered;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonIn {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

/// Fields the model does not name (worktree, reviewers) are ignored.
#[derive(Debug, Clone, Deserialize)]
pub struct Cache {
    pub at: u64,
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    pub links: Vec<TopLink>,
    #[serde(default)]
    pub buttons: Ordered<ButtonIn>,
    #[serde(default)]
    pub message: Option<String>,
    /// The progress bar reads only whether there are any.
    #[serde(default)]
    pub merged: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub cache: Cache,
    #[serde(default)]
    pub state: Option<StateCard>,
}

#[must_use]
pub fn top(input: Input) -> Top {
    let Input { ws, cache, state } = input;

    Top {
        ws,
        at: cache.at,
        headline: cache.headline,
        title: cache.title,
        links: cache.links,
        buttons: cache
            .buttons
            .iter()
            .map(|(key, button)| TopButton {
                key: key.to_owned(),
                text: button.text.clone(),
                color: button.color.clone(),
            })
            .collect(),
        message: cache.message,
        state,
    }
}
