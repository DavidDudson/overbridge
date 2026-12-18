//! `topModel` of `src/gui-model.ts`.

use std::collections::BTreeMap;

use ob_proto::gui::{StateCard, Top, TopButton, TopLink};
use serde::Deserialize;
use serde_json::Value;

use crate::Ordered;

/// What a button's `status` command last printed.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ButtonIn {
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
}

/// What `refreshTop` stores (`TopCache`), less what the GUI does not show. A link's PR may carry more than the model
/// names (the worktree it acts in, its reviewers); those fields are read past.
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
    /// The PRs of the workspace that have merged; the progress bar reads only whether there are any.
    #[serde(default)]
    pub merged: BTreeMap<String, Value>,
}

/// The inputs of `GET /view/top/<ws>`.
#[derive(Debug, Clone, Deserialize)]
pub struct Input {
    pub ws: String,
    pub cache: Cache,
    #[serde(default)]
    pub state: Option<StateCard>,
}

/// The top panel of workspace `ws`: its links, then its buttons in the order the cache lists them.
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
